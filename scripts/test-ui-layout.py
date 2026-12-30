"""Offline guard for migrated Studio surfaces. Add each new UI module here."""
from pathlib import Path
import re
import sys

surfaces = [Path("crates/aurora-editor/src/view"), Path("crates/aurora-picker/src/permission"), Path("crates/aurora-settings/src/permissions"), Path("crates/aurora-shell/src/tray_menu")]
forbidden = {
    "raster bridge": r"\b(?:fitted_canvas_node|canvas_node|present_canvas\w*|RasterSurface)\b",
    "manual control box": r"\b(?:Rect|SceneRect|PixelRect|R)::(?:new|xywh|from_floats)\s*\(",
    "manual row stepping": r"\b(?:x|y|left|right|top|bottom)\s*[-+]=",
    "caption-specific sizing": r"\bmeasure(?:_(?:styled|input|wrapped_styled)(?:_at_scale)?)?\s*\(",
    "manual scene painting": r"\b(?:SceneNode::new|(?:f|frame)\.(?:box_|label|left))\s*\(",
}
errors = []
for surface in surfaces:
    files = list(surface.rglob("*.rs"))
    root = surface.with_suffix(".rs")
    if not root.is_file() or (not files and surface.name not in {"permission", "permissions", "tray_menu"}):
        errors.append(f"missing migrated module {surface}")
        continue
    # The adapter only converts between the two logical rectangle types.
    adapter = root.read_text()
    if "layout_at_scale(" not in adapter or "widgets::" not in adapter:
        errors.append(f"{root}: missing scale-aware layout or shared controls")
    for path in [root, *files]:
        for line_no, source in enumerate(path.read_text().splitlines(), 1):
            code = source.split("//", 1)[0]
            for reason, pattern in forbidden.items():
                if path == root and code.strip() in {
                    "Rect::new(r.left, r.top, r.width(), r.height())",
                    "R::xywh(r.x, r.y, r.width, r.height)",
                }:
                    continue
                if re.search(pattern, code):
                    errors.append(f"{path}:{line_no}: {reason}: {code.strip()}")
if errors:
    sys.exit("\n".join(errors))
print(f"Declarative UI guard passed for {len(surfaces)} migrated surface(s)")
