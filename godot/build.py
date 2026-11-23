#!/usr/bin/env python3
"""Build and install the actual native-host Cargo artifact with its notices."""
import hashlib
import json
import pathlib
import shutil
import subprocess
import sys
import tarfile

ROOT = pathlib.Path(__file__).resolve().parent.parent


def run(*args):
    return subprocess.check_output(args, cwd=ROOT).decode().strip()


def source_identity(root):
    names = subprocess.check_output(
        ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"],
        cwd=root,
    ).split(b"\0")
    digest = hashlib.sha256()
    for raw in sorted(set(names)):
        if not raw:
            continue
        path = pathlib.Path(root) / raw.decode()
        if raw.decode().split("/")[0] not in {"Cargo.toml", "Cargo.lock", "src", "godot"}:
            continue
        if path.is_file():
            digest.update(raw + b"\0" + hashlib.sha256(path.read_bytes()).digest())
    return {
        "head": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root).decode().strip(),
        "build_inputs_sha256": digest.hexdigest(),
        "dirty": bool(subprocess.check_output(["git", "status", "--porcelain"], cwd=root)),
    }


def main():
    destination = pathlib.Path(sys.argv[1]).resolve()
    profile = sys.argv[2]
    if profile not in {"debug", "release"}:
        raise SystemExit("Profile must be debug or release")
    version = run("rustc", "-vV")
    target = next(line.removeprefix("host: ") for line in version.splitlines() if line.startswith("host: "))
    supported = {"aarch64-apple-darwin", "x86_64-apple-darwin",
                 "x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc",
                 "x86_64-pc-windows-gnu"}
    if target not in supported:
        raise SystemExit(f"No extension manifest entry for native target {target}")
    # An explicit native target prevents inherited cross-target configuration.
    command = ["cargo", "build", "--manifest-path", str(ROOT / "Cargo.toml"),
               "-p", "rust_conveyor_godot", "--target", target,
               "--profile", "dev" if profile == "debug" else "release",
               "--message-format=json-render-diagnostics"]
    process = subprocess.run(command, cwd=ROOT, stdout=subprocess.PIPE, text=True)
    artifact = None
    for line in process.stdout.splitlines():
        message = json.loads(line)
        if message.get("reason") == "compiler-artifact" and message["target"]["name"] == "rust_conveyor_godot":
            artifact = next((pathlib.Path(name) for name in message["filenames"]
                             if pathlib.Path(name).suffix in {".dylib", ".so", ".dll"}), None)
    if process.returncode or artifact is None or not artifact.is_file():
        raise SystemExit(process.returncode or "Cargo did not report a native shared library")
    destination.mkdir(parents=True, exist_ok=True)
    (destination / "bin").mkdir(exist_ok=True)
    shutil.copy2(artifact, destination / "bin" / artifact.name)
    shutil.copy2(ROOT / "godot/addons/rust_conveyor/rust_conveyor.gdextension", destination)
    shutil.copy2(ROOT / "LICENSE", destination)
    shutil.copy2(ROOT / "docs/specs/host-api.md", destination / "host-api.md")

    metadata = json.loads(run("cargo", "metadata", "--format-version", "1", "--filter-platform", target))
    packages = {entry["id"]: entry for entry in metadata["packages"]}
    nodes = {entry["id"]: entry for entry in metadata["resolve"]["nodes"]}
    pending = [entry["id"] for entry in packages.values() if entry["name"] == "rust_conveyor_godot"]
    dependencies = set()
    while pending:
        identity = pending.pop()
        if identity in dependencies:
            continue
        dependencies.add(identity)
        pending.extend(nodes[identity]["dependencies"])
    notices = destination / "notices"
    notices.mkdir(exist_ok=True)
    inventory = []
    for identity in sorted(dependencies):
        package = packages[identity]
        if package["name"] in {"rust_conveyor", "rust_conveyor_godot"}:
            continue
        directory = pathlib.Path(package["manifest_path"]).parent
        files = [file for file in directory.iterdir()
                 if file.is_file() and file.name.upper().startswith(
                     ("LICENSE", "COPYING", "COPYRIGHT", "NOTICE", "ATTRIBUTION"))]
        if package.get("license_file"):
            files.append(directory / package["license_file"])
        copied = []
        for file in sorted(set(files)):
            name = f'{package["name"]}-{package["version"]}-{file.name}'
            shutil.copy2(file, notices / name)
            copied.append("notices/" + name)
        if package.get("license") == "MPL-2.0":
            # The published gdext crates omit a root LICENSE. Distribute their
            # exact unmodified sources and tell recipients where MPL is found.
            sources = destination / "sources"
            sources.mkdir(exist_ok=True)
            archive_name = f'{package["name"]}-{package["version"]}.tar.gz'
            with tarfile.open(sources / archive_name, "w:gz") as archive:
                archive.add(directory, arcname=f'{package["name"]}-{package["version"]}')
            name = f'{package["name"]}-{package["version"]}-NOTICE.txt'
            (notices / name).write_text(
                f'{package["name"]} {package["version"]} is licensed under MPL-2.0.\n'
                'This dependency is unmodified. Its complete corresponding source,\n'
                f'including original copyright/license headers, is in sources/{archive_name}.\n'
                'You can obtain the Mozilla Public License 2.0 at\n'
                'https://www.mozilla.org/MPL/2.0/ .\n')
            copied.append("notices/" + name)
        elif not copied and package["name"] == "nanoserde-derive":
            parent = next(value for value in packages.values() if value["name"] == "nanoserde")
            license_path = pathlib.Path(parent["manifest_path"]).parent / "LICENSE-MIT"
            name = f'nanoserde-derive-{package["version"]}-LICENSE-MIT'
            shutil.copy2(license_path, notices / name)
            copied.append("notices/" + name)
        if not copied:
            raise SystemExit(f'Unresolved notices for {package["name"]} {package["version"]}')
        inventory.append({"name": package["name"], "version": package["version"],
                          "license": package.get("license"), "notices": copied})
    (destination / "THIRD_PARTY.json").write_text(json.dumps(inventory, indent=2) + "\n")
    manifest = {
        "target": target, "profile": profile, "rustc": version,
        "cargo": run("cargo", "--version"), "source": source_identity(ROOT),
        "cargo_lock_sha256": hashlib.sha256((ROOT / "Cargo.lock").read_bytes()).hexdigest(),
        "binary": "bin/" + artifact.name,
        "binary_sha256": hashlib.sha256(artifact.read_bytes()).hexdigest(),
        "descriptor_sha256": hashlib.sha256(
            (destination / "rust_conveyor.gdextension").read_bytes()).hexdigest(),
        "command": command,
    }
    (destination / "build.json").write_text(json.dumps(manifest, indent=2) + "\n")
    print(f"Installed reported Cargo artifact for {target}: {destination}")


if __name__ == "__main__":
    main()
