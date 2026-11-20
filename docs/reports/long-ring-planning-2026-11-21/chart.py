import json
from html import escape
from pathlib import Path

tmp = Path("/tmp/rust-conveyor-long-ring-planning")
root = Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
data = json.loads((tmp / "analysis.json").read_text())
dest = root / "docs/reports/long-ring-planning-2026-11-21"
dest.mkdir(exist_ok=True)
svg = ['<svg xmlns="http://www.w3.org/2000/svg" width="1160" height="760" viewBox="0 0 1160 760" role="img" aria-label="长环原超限帧规划时间分布与规划阶段耗时">',
       '<rect width="1160" height="760" fill="#f7f9fc"/>',
       '<style>text{font-family:system-ui,-apple-system,sans-serif;fill:#20314b}.title{font-size:25px;font-weight:700}.sub{font-size:15px;fill:#52657e}.label{font-size:16px}.value{font-size:16px;font-weight:600}</style>']


def text(x, y, value, cls="label"):
    svg.append(f'<text x="{x}" y="{y}" class="{cls}">{escape(str(value))}</text>')


text(40, 44, "长环：固定规划成本与孤立尖峰", "title")
text(40, 73, "8192 个独立段 · 32768 件 · 原始 10000 帧 · 超限集合 1192 帧", "sub")
text(40, 122, "原 1192 个整帧超限帧的规划时间", "title")
hist = data["original"]["selected_histogram_plan_ms"]
entries = [r for r in hist if r["n"]]
for i, row in enumerate(entries):
    y = 152 + i * 36
    label = f'{row["lo"]}–{row["hi"]} ms'
    text(40, y + 19, label)
    width = row["n"] / 727 * 380
    color = "#3265cf" if row["lo"] < 10 else "#cb5b40"
    svg.append(f'<rect x="157" y="{y}" width="{width:.2f}" height="25" rx="4" fill="{color}"/>')
    text(166 + width, y + 19, f'{row["n"]} 帧')
text(40, 393, "96.64% 的规划低于 7ms；仅 6 帧规划自身超过 10ms", "sub")

text(650, 122, "粗分回放：规划均值 5.502ms", "title")
group = data["coarse"]["all"]
names = {
    "plan_seed_predict_ns": "初始预测", "plan_propagate_ns": "前沿传播",
    "plan_setup_ns": "检查 / 初始化", "plan_ready_ns": "ready 扫描",
    "plan_objects_ns": "结果构造", "plan_cleanup_ns": "scratch 释放",
}
for i, (key, label) in enumerate(names.items()):
    y = 152 + i * 36
    share = group["phase_share"][key]
    color = "#3265cf" if i == 0 else "#248884" if i == 1 else "#8393ad"
    text(650, y + 19, label)
    svg.append(f'<rect x="810" y="{y}" width="{share*450:.2f}" height="25" rx="4" fill="{color}"/>')
    text(817 + share * 450, y + 19, f'{share*100:.2f}%')
text(650, 393, "初始预测 + 前沿传播 = 83.57%", "sub")
text(40, 460, "原 6 个规划尖峰：相同 attempt 在干净回放中的变化", "title")
text(40, 488, "各组非计时字段全部一致；消失的尖峰不等于已完成优化。", "sub")
peaks = data["control1"]["original_top_attempts_replay"][:6]
for i, row in enumerate(peaks):
    x = 55 + i * 179
    original = row["original_plan_ns"] / 1e6
    replay = row["replay_plan_ns"] / 1e6
    svg.append(f'<rect x="{x}" y="{680-original*5.8:.2f}" width="48" height="{original*5.8:.2f}" rx="4" fill="#cb5b40"/>')
    svg.append(f'<rect x="{x+56}" y="{680-replay*5.8:.2f}" width="48" height="{replay*5.8:.2f}" rx="4" fill="#248884"/>')
    text(x, 704, f'attempt {row["attempt"]}')
    text(x, 730, f'{original:.2f} → {replay:.2f}ms', "sub")
svg.append("</svg>")
(dest / "planning-distribution.svg").write_text("\n".join(svg))
print(dest / "planning-distribution.svg")
