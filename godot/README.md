# RustConveyor Godot addon

The addon requires Godot 4.7 or later. This implementation has been tested on
macOS arm64 with Godot 4.7.2; the Linux/Windows manifest entries are build targets,
not evidence of platform validation.

From the source repository:

```sh
bash godot/install.sh /path/to/game release
bash godot/package.sh /path/to/new-addon-bundle release
```

Building requires Cargo, Rust (declared minimum 1.94) and Python 3. The scripts
explicitly build for `rustc`'s native host target and copy the library named by
Cargo's build output. Target-directory configuration is honored; inherited
cross-target settings do not change the native-host bundle.

For a standalone bundle, copy its `addons/rust_conveyor/` directory into the
game's `addons/` directory. The bundle contains a binary for the build host's
operating system and architecture. Restart the editor after installation;
the native library cannot be hot reloaded. No Rust compiler or source checkout
is needed by the receiving game.
Keep the complete addon directory: its `LICENSE`, `notices/`,
`THIRD_PARTY.json`, `host-api.md` and `build.json` accompany the binary.
`build.json` records its SHA-256, target, profile, toolchain, Cargo lock hash
and source-input fingerprint. A pre-existing library is never selected by
assuming Cargo's output directory.

Instantiate `RustConveyorNetwork` through `ClassDB` and check the `ok` field
on command results. The class is `RefCounted` and needs no Autoload.
The public contract is `host-api.md` in the bundle, or
[`docs/specs/host-api.md`](../docs/specs/host-api.md) in the source repository.
Geometry, inventory, recipes and rendering remain owned by the game.

The bridge uses signed 64-bit identities and packed batch arrays. Unsupported
policies return an error. A failed transport instance must stop; restore a
combined game and transport checkpoint rather than retrying partially applied
simulation state.
