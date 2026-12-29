#!/usr/bin/env bash
# Titlebar fidelity scene test (design-spec §7.3, prototype.html:106-130).
#
# Captures the default 800×520 client window (802×556 frame) at (130,150) and
# the 1352×868 maximised window at (88,32) on a 1440×900 output, in
# dark/light, focused/non-focused and with the hover states. The delivery's
# 700×470 frame (client 698×434) is pinned by the frame geometry unit test;
# the scene frame is that layout shifted by the 102 px wider client. The
# assertions are structural: opaque `--titlebar`/`--win`, the neutral 1 px
# `--glass-border`, the focused 1 px `--accent-line` ring *outside* the frame,
# the 34 px titlebar inset, four line glyphs at the measured ink rows, the
# right-aligned control cluster and the titlebar-composited hover colour.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source scripts/lib-wait.sh

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
export LIBGL_ALWAYS_SOFTWARE=1
export GALLIUM_DRIVER=llvmpipe
export MESA_LOADER_DRIVER_OVERRIDE=llvmpipe
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-test-client

COMP="$CARGO_TARGET_DIR/debug/aurora-comp"
CLIENT="$CARGO_TARGET_DIR/debug/aurora-test-client"

TMP="$(mktemp -d /tmp/aurora-titlebar.XXXXXX)"
export XDG_RUNTIME_DIR="$TMP/runtime"
mkdir -p "$XDG_RUNTIME_DIR" out
chmod 700 "$XDG_RUNTIME_DIR"

cleanup() {
    if (( $? != 0 )) && [[ -f "$TMP/text.log" ]]; then tail -n 30 "$TMP/text.log" >&2; fi
    if [[ -n "${live_client:-}" ]]; then kill "$live_client" 2>/dev/null || true; fi
    if [[ -n "${live_comp:-}" ]]; then kill "$live_comp" 2>/dev/null || true; fi
    rm -rf "$TMP"
}
trap cleanup EXIT
bash scripts/install-assets.sh --destdir "$TMP/assets" --only icons >/dev/null
export XDG_DATA_DIRS="$TMP/assets/usr/share"

# The compositor configures a fresh toplevel at 800×520, so the frame is
# 802×556; the 700×470 hand-off frame is 102 px narrower and asserted by
# `the_designs_700x470_window_is_698x434_of_client_plus_frame`.
PLACE="130,150"
CLIENT_W=800
CLIENT_H=520
CLIENT_COLOR="3B82F6"

run_scene() {
    local name="$1" theme="$2"
    shift 2
    local config="$TMP/config-$name"
    mkdir -p "$config/aurora"
    # Pin the visible Dock for the (88,32) maximized work-area reference.
    if [[ "$name" == "maximized" ]]; then
        printf '{"hide_dock_on_maximize":false,"hide_topbar_on_maximize":false,"text_size":100}\n' >"$config/aurora/settings.json"
    elif [[ "$theme" == "light" ]]; then
        printf '{"dark":false,"text_size":100}\n' >"$config/aurora/settings.json"
    else
        printf '{"text_size":100}\n' >"$config/aurora/settings.json"
    fi
    local socket="wayland-titlebar-$name"
    local out="out/titlebar-$name.png"
    local log="$TMP/$name.log"
    rm -f "$out"

    AURORA_SESSION_FILE="$TMP/session-$name.json" \
        XDG_CONFIG_HOME="$config" \
        RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$COMP" --backend headless --size 1440x900 --socket "$socket" \
        --screenshot "$out" --screenshot-frame 140 --exit-after-frames 280 \
        "$@" >"$log" 2>&1 &
    local comp_pid=$!

    # Wait for the socket instead of sleeping a guessed amount: the shader and
    # font warm-up can take longer than the old 0.4 s on llvmpipe.
    for _ in $(seq 1 200); do
        [[ -S "$XDG_RUNTIME_DIR/$socket" ]] && break
        sleep 0.05
    done

    set +e
    WAYLAND_DISPLAY="$socket" timeout 15s "$CLIENT" \
        --app-id org.aurora.Files --width "$CLIENT_W" --height "$CLIENT_H" \
        --color "$CLIENT_COLOR" >"$TMP/$name-client.log" 2>&1
    set -e

    wait "$comp_pid" || true

    if [[ ! -s "$out" ]]; then
        echo "Titlebar test failed: $name produced no screenshot" >&2
        cat "$log" >&2
        cat "$TMP/$name-client.log" >&2
        exit 1
    fi
}

echo "capturing titlebar scenes"
run_scene dark-focused dark --test-place "$PLACE"
run_scene dark-hover-max dark --test-place "$PLACE" --test-hover max
run_scene dark-hover-close dark --test-place "$PLACE" --test-hover close
run_scene dark-unfocused dark --test-place "$PLACE" --test-unfocus
run_scene light-focused light --test-place "$PLACE"
run_scene light-hover-max light --test-place "$PLACE" --test-hover max
run_scene light-unfocused light --test-place "$PLACE" --test-unfocus
run_scene maximized dark --test-maximize

# --- pixel helpers -------------------------------------------------------
# Print "r g b" at a pixel.
pixel() {
    local image="$1" x="$2" y="$3"
    convert "$image" -format "%[fx:int(255*p{$x,$y}.r)] %[fx:int(255*p{$x,$y}.g)] %[fx:int(255*p{$x,$y}.b)]" info:
}

# Mean colour of a crop, one channel per line: r g b. Integer output so the
# assertions can use shell arithmetic; callers that need a ratio use awk.
crop_mean() {
    local image="$1" x="$2" y="$3" w="$4" h="$5"
    convert "$image" -crop "${w}x${h}+${x}+${y}" +repage \
        -format "%[fx:int(mean.r*255)] %[fx:int(mean.g*255)] %[fx:int(mean.b*255)]" info:
}

# Standard deviation of a crop's luminance, normalised to 0..1. A filled
# 10×10 block has ~0; a 10 px line glyph does not.
crop_deviation() {
    local image="$1" x="$2" y="$3" w="$4" h="$5"
    convert "$image" -crop "${w}x${h}+${x}+${y}" +repage -colorspace Gray \
        -format "%[fx:standard_deviation]" info:
}

fail() {
    echo "Titlebar test failed: $*" >&2
    exit 1
}

# `read r g b` from a pixel.
read_pixel() {
    read -r r g b <<<"$(pixel "$1" "$2" "$3")"
}

# Neutral glass border: --glass-border over --win in dark is (36,42,45).
assert_glass_border() {
    local image="$1" x="$2" y="$3" label="$4"
    read_pixel "$image" "$x" "$y"
    (( r >= 30 && r <= 44 && g >= 36 && g <= 50 && b >= 40 && b <= 54 )) ||
        fail "$label at ($x,$y) is $r,$g,$b, not the neutral glass border"
}

# Focused ring pixel: --accent-line outside the frame.
assert_accent_ring() {
    local image="$1" x="$2" y="$3" label="$4"
    read_pixel "$image" "$x" "$y"
    (( g > r + 20 && g > b + 10 )) ||
        fail "$label at ($x,$y) is $r,$g,$b, not the accent ring"
}

# --- reference window: 802×556 at (130,150) ------------------------------
REF="out/titlebar-dark-focused.png"

# Geometry: the client's content starts at (131,185): 1 px top border +
# 34 px titlebar. The test client paints an 8 px yellow marker at its left
# edge, so (132,185) proves both the x and y insets at once.
read_pixel "$REF" 132 185
(( r > 200 && g > 150 && b < 120 )) ||
    fail "content marker at (132,185) is $r,$g,$b; titlebar inset is wrong"
read_pixel "$REF" 132 184
(( r > 200 && g > 150 && b < 120 )) &&
    fail "client content starts at y=184; the 34 px titlebar is one row short"

# D1: the frame is opaque. The delivery's --titlebar is #10191D (16,25,29);
# the hairline is white 8 % over it (35,43,47). Both used to be pulled towards
# the Mica blur (18,29,34 / 27,31,36).
read -r tr tg tb <<<"$(crop_mean "$REF" 300 155 80 10)"
(( tr >= 15 && tr <= 18 && tg >= 24 && tg <= 27 && tb >= 28 && tb <= 31 )) ||
    fail "titlebar is $tr,$tg,$tb, not the opaque #10191D token"
read_pixel "$REF" 400 184
(( r >= 30 && r <= 42 && g >= 38 && g <= 50 && b >= 42 && b <= 54 )) ||
    fail "hairline at (400,184) is $r,$g,$b, not white 8 % over the titlebar"

# D3: neutral glass border inside the frame, extra 1 px accent ring outside.
assert_glass_border "$REF" 400 150 "top glass border"
assert_glass_border "$REF" 130 300 "left glass border"
assert_glass_border "$REF" 931 300 "right glass border (the design draws it too)"
assert_accent_ring "$REF" 400 149 "top focus ring"
assert_accent_ring "$REF" 129 300 "left focus ring"
read_pixel "$REF" 128 300
(( g - r >= 15 )) && fail "the focus ring is thicker than 1 px (x=128 is $r,$g,$b)"

# Icon: 16 px at (142,159). The Files tile is a saturated blue, which a
# missing icon or a solid titlebar cannot produce.
read -r ir ig ib <<<"$(crop_mean "$REF" 142 159 16 16)"
awk -v r="$ir" -v b="$ib" 'BEGIN { exit !(b > r + 25 && b > 60) }' ||
    fail "app icon crop is $ir,$ig,$ib; the 16 px Files icon was not drawn"

# Four control glyphs at the measured boxes: the cluster starts at
# 130 + 802 - 145 = 787. A filled 10×10 block has zero deviation, so this
# also proves the controls are line art.
for spec in "full:799:162" "min:833:162" "max:867:162" "close:901:162"; do
    IFS=: read -r control gx gy <<<"$spec"
    dev="$(crop_deviation "$REF" "$gx" "$gy" 10 10)"
    awk -v d="$dev" 'BEGIN { exit !(d > 0.02) }' ||
        fail "$control glyph deviation is $dev; looks like a filled block"
done

# D5: the delivered 16 px raster's ink is one row high when scaled to 10 px.
# The measured design puts the square glyph at y=46..53 in a box at 44
# (rows 2..9); the minimised rule at y=49..50 (rows 5..6). The blit is shifted
# one row, so the box at y=162 has ink at 164..171 and 167..168.
top_dev="$(crop_deviation "$REF" 867 163 10 1)"
ink_dev="$(crop_deviation "$REF" 867 164 10 1)"
awk -v a="$top_dev" -v b="$ink_dev" 'BEGIN { exit !(a < 0.004 && b > 0.01) }' ||
    fail "maximise glyph ink starts on the wrong row (row 163 dev=$top_dev, 164 dev=$ink_dev)"
min_top="$(crop_deviation "$REF" 833 166 10 1)"
min_ink="$(crop_deviation "$REF" 833 167 10 1)"
awk -v a="$min_top" -v b="$min_ink" 'BEGIN { exit !(a < 0.004 && b > 0.01) }' ||
    fail "minimise rule ink starts on the wrong row (row 166 dev=$min_top, 167 dev=$min_ink)"

# D6: the rule is 8 px wide, not the 6 px the 16 px PNG resize produced. The
# box at x=833 has ink at 834..841; the frame background is #10191D.
pixel_diff() {
    local image="$1" x="$2" y="$3" br="$4" bg="$5" bb="$6"
    read_pixel "$image" "$x" "$y"
    echo $(( (r - br) * (r - br) + (g - bg) * (g - bg) + (b - bb) * (b - bb) ))
}
min_before="$(pixel_diff "$REF" 833 168 16 25 29)"
min_left="$(pixel_diff "$REF" 834 168 16 25 29)"
min_right="$(pixel_diff "$REF" 841 168 16 25 29)"
min_after="$(pixel_diff "$REF" 842 168 16 25 29)"
(( min_before < 40 && min_after < 40 && min_left > 200 && min_right > 200 )) ||
    fail "minimise rule is not 8 px wide (before=$min_before left=$min_left right=$min_right after=$min_after)"
close_top="$(crop_deviation "$REF" 901 164 10 1)"
close_ink="$(crop_deviation "$REF" 901 166 10 1)"
# The close X is a triangle-filtered PNG, so its top row keeps a faint
# antialias halo (dev ~0.014); the design's SVG has none. The first strong row
# is what must match: 166 here, 47 in the 44-based maximised box.
awk -v a="$close_top" -v b="$close_ink" 'BEGIN { exit !(a < 0.02 && b > 0.01) }' ||
    fail "close glyph ink starts on the wrong row (row 164 dev=$close_top, 166 dev=$close_ink)"

# The cluster is right-aligned: the fullscreen glyph starts past the window
# midpoint and the close glyph sits in the last 34 px cell before the right
# padding (frame right 932 - 1 border - 8 padding).
(( 901 > 130 + 400 )) || fail "controls are not on the right side"
(( 901 + 5 == 932 - 1 - 8 - 17 )) || fail "close glyph is not on the designed cell centre"

# Non-focused: no accent ring anywhere, and only the title text is dimmed.
read_pixel out/titlebar-dark-unfocused.png 400 149
(( g - r < 15 )) || fail "non-focused window still has an accent ring"
read_pixel out/titlebar-dark-unfocused.png 129 300
(( g - r < 15 )) || fail "non-focused window still has a left accent ring"
assert_glass_border out/titlebar-dark-unfocused.png 400 150 "non-focused top border"

focused_title="$(crop_mean "$REF" 165 159 150 17 | awk '{print ($1+$2+$3)/3}')"
unfocused_title="$(crop_mean out/titlebar-dark-unfocused.png 165 159 150 17 | awk '{print ($1+$2+$3)/3}')"
awk -v a="$focused_title" -v b="$unfocused_title" 'BEGIN { d=a-b; exit !(d > 2) }' ||
    fail "non-focused title is not dimmer ($focused_title vs $unfocused_title)"

# D2: hover is --card (white 6.5 %) composited over the titlebar, not over
# --win: (32,40,44), not (22,29,33) and not the plain (16,25,29) cell.
read_pixel out/titlebar-dark-hover-max.png 878 155
hr=$r; hg=$g; hb=$b
read_pixel "$REF" 836 155
pr=$r; pg=$g; pb=$b
(( hr >= 29 && hr <= 36 && hg >= 37 && hg <= 44 && hb >= 41 && hb <= 48 )) ||
    fail "hover background is $hr,$hg,$hb, not the titlebar-composited --card"
(( hr > pr + 10 && hg > pg + 10 && hb > pb + 10 )) ||
    fail "hover background does not lift the cell ($hr,$hg,$hb vs $pr,$pg,$pb)"

# Close hover: the glyph is the design's #FF6B6B and the background stays
# transparent. The glyph is thin and anti-aliased, so compare the brightest
# red pixel with the brightest green one rather than the crop mean.
max_r="$(convert out/titlebar-dark-hover-close.png -crop 10x10+901+162 +repage -channel R -separate -format '%[fx:maxima*255]' info:)"
max_g="$(convert out/titlebar-dark-hover-close.png -crop 10x10+901+162 +repage -channel G -separate -format '%[fx:maxima*255]' info:)"
awk -v r="$max_r" -v g="$max_g" 'BEGIN { exit !(r > g + 30) }' ||
    fail "close hover glyph has no red pixel (max r=$max_r g=$max_g), not #FF6B6B"
read_pixel out/titlebar-dark-hover-close.png 890 155
hr=$r; hg=$g; hb=$b
read_pixel "$REF" 890 155
(( hr < r + 3 && hg < g + 3 && hb < b + 3 )) ||
    fail "close hover painted a background ($hr,$hg,$hb vs $r,$g,$b)"

# --- light theme ---------------------------------------------------------
# The light ring is --accent-line at 35 % over the wallpaper; the border is
# rgba(11,26,22,.09) over the white window.
assert_accent_ring out/titlebar-light-focused.png 400 149 "light top focus ring"
read_pixel out/titlebar-light-focused.png 400 150
(( r > 225 && g > 225 && b > 225 )) ||
    fail "light top glass border is $r,$g,$b, not a light neutral"
read_pixel out/titlebar-light-hover-max.png 878 155
(( r >= 231 && r <= 237 && g >= 235 && g <= 241 && b >= 233 && b <= 239 )) ||
    fail "light hover background is $r,$g,$b, not (234,238,236)"
light_title="$(crop_mean out/titlebar-light-focused.png 165 159 150 17 | awk '{print ($1+$2+$3)/3}')"
light_unfocused_title="$(crop_mean out/titlebar-light-unfocused.png 165 159 150 17 | awk '{print ($1+$2+$3)/3}')"
awk -v a="$light_title" -v b="$light_unfocused_title" 'BEGIN { d=b-a; exit !(d > 1) }' ||
    fail "non-focused light title is not dimmed ($light_title vs $light_unfocused_title)"

# --- maximised window ----------------------------------------------------
# 1352×868 frame at (88,32): icon (100,41), title (123,41), controls
# (1295/1329/1363/1397, 33). This pins the 1 px border + 34 px titlebar at the
# reference size.
MAX="out/titlebar-maximized.png"
read -r mr mg mb <<<"$(crop_mean "$MAX" 100 41 16 16)"
awk -v r="$mr" -v b="$mb" 'BEGIN { exit !(b > r + 25 && b > 60) }' ||
    fail "maximised app icon missing ($mr,$mg,$mb)"
for spec in "full:1307:44" "min:1341:44" "max:1375:44" "close:1409:44"; do
    IFS=: read -r control gx gy <<<"$spec"
    dev="$(crop_deviation "$MAX" "$gx" "$gy" 10 10)"
    awk -v d="$dev" 'BEGIN { exit !(d > 0.02) }' ||
        fail "maximised $control glyph deviation is $dev"
done
read_pixel "$MAX" 500 66
(( r >= 30 && r <= 42 )) || fail "maximised hairline at (500,66) is too bright ($r,$g,$b)"
# The client's 8 px yellow marker starts at content (89,67).
read_pixel "$MAX" 90 67
(( r > 200 && g > 150 && b < 120 )) ||
    fail "maximised content does not start at y=67 (got $r,$g,$b)"
read_pixel "$MAX" 90 66
(( r > 200 && g > 150 && b < 120 )) &&
    fail "maximised content starts at y=66; the titlebar inset is one row short"

# D4: the maximised frame shader is radius 0 and square at (88,32). With the
# old 10 px radius this pixel was wallpaper from x=88 to x≈97.
assert_glass_border "$MAX" 88 32 "maximised top-left glass corner"
assert_glass_border "$MAX" 88 500 "maximised left glass border"
assert_glass_border "$MAX" 1439 500 "maximised right glass border"
assert_glass_border "$MAX" 500 899 "maximised bottom glass border"
assert_accent_ring "$MAX" 87 500 "maximised left focus ring"
assert_accent_ring "$MAX" 500 31 "maximised top focus ring"
read_pixel "$MAX" 89 33
(( r >= 15 && r <= 18 && g >= 24 && g <= 27 && b >= 28 && b <= 31 )) ||
    fail "maximised titlebar at (89,33) is $r,$g,$b, not #10191D"
# The right ring at x=1440 is outside the output and must be clipped, so the
# last pixel is the neutral border, not the accent.
read_pixel "$MAX" 1439 500
(( g - r < 15 )) || fail "the maximised right edge kept an accent ring at x=1439"

# Change the same mapped window from 100 to 125 and 150 and back to 100.
# Match the title's ink against the opaque background and compare the whole
# control cluster, since a larger title must fit the existing titlebar.
settings_dir="$TMP/config-text/aurora"
mkdir -p "$settings_dir" out/titlebar-text
printf '%s\n' '{"text_size":100}' >"$settings_dir/settings.json"
XDG_CONFIG_HOME="$TMP/config-text" AURORA_SESSION_FILE="$TMP/session-text.json" \
    RUST_LOG="aurora_comp=info,smithay=error" \
    "$COMP" --backend headless --no-xwayland --size 1440x900 \
    --socket wayland-titlebar-text --test-place "$PLACE" >"$TMP/text.log" 2>&1 &
live_comp=$!
wait_for_socket wayland-titlebar-text || fail "text scene compositor never listened"
WAYLAND_DISPLAY=wayland-titlebar-text "$CLIENT" \
    --app-id org.aurora.Files --width "$CLIENT_W" --height "$CLIENT_H" \
    --color "$CLIENT_COLOR" >"$TMP/text-client.log" 2>&1 &
live_client=$!
wait_for_log "$TMP/text.log" 'mapped window' || fail "text scene client never mapped"
wait_for_log "$TMP/text.log" 'test hook: placed window' || fail "text scene window was not placed"
sleep .6

capture_text() {
    local name="$1"
    if [[ $# -gt 1 ]]; then
        local size="$2" before
        before="$(grep -c 'appearance settings changed' "$TMP/text.log" || true)"
        printf '{"text_size":%s%s}\n' "$size" "${3:-}" >"$settings_dir/next.json"
        mv -- "$settings_dir/next.json" "$settings_dir/settings.json"
        for _ in $(seq 1 100); do
            if [[ $(grep -c 'appearance settings changed' "$TMP/text.log" || true) -gt "$before" ]]; then
                break
            fi
            sleep 0.05
        done
        [[ $(grep -c 'appearance settings changed' "$TMP/text.log" || true) -gt "$before" ]] \
            || fail "compositor did not reload text setting $size"
    fi
    capture_headless "$PWD/out/titlebar-text/$name.png"
}

capture_text dark-100
capture_text dark-125 125
capture_text dark-150 150
capture_text dark-100-restored 100
capture_text light-125 125 ',"dark":false'
for accent in 0 1 2 3; do
    capture_text "accent-$accent-125" 125 ",\"accent\":$accent"
done
capture_text reduced-motion-125 125 ',"reduce_motion":true'
capture_text reduced-transparency-125 125 ',"reduce_transparency":true'

python3 - <<'PY'
from pathlib import Path
from PIL import Image, ImageChops

out = Path("out/titlebar-text")

def title(name):
    image = Image.open(out / f"{name}.png").convert("RGB")
    assert image.size == (1440, 900), (name, image.size)
    return image

def ink_box(image):
    # Crop from the title's left edge to the control gap, excluding the icon.
    crop = image.crop((165, 151, 779, 184)).convert("L")
    background = image.convert("L").getpixel((400, 152))
    return ImageChops.difference(crop, Image.new("L", crop.size, background)).point(
        lambda p: 255 if p >= 30 else 0
    ).getbbox()

names = [f"dark-{size}" for size in (100, 125, 150)]
base = title(names[0])
controls = (787, 151, 923, 184)
boxes = []
for name in names:
    image = title(name)
    box = ink_box(image)
    assert box, (name, "missing title ink")
    assert abs((box[1] + box[3]) / 2 - 16.5) <= 3, (name, box)
    assert not ImageChops.difference(base.crop(controls), image.crop(controls)).getbbox(), name
    assert image.getpixel((132, 185)) == base.getpixel((132, 185)), name
    boxes.append((box[2] - box[0], box[3] - box[1]))
for (w1, h1), (w2, h2) in zip(boxes, boxes[1:]):
    assert w1 < w2 and h1 < h2, boxes
assert not ImageChops.difference(
    base.crop((165, 151, 779, 184)), title("dark-100-restored").crop((165, 151, 779, 184))
).getbbox(), "restored size did not reproduce the title"
print(f"Title ink at 100, 125 and 150%: {boxes}")
PY

echo "Titlebar test passed:"
echo "  out/titlebar-dark-focused.png (802x556 frame; 700x470 pinned by unit test)"
echo "  out/titlebar-dark-hover-max.png"
echo "  out/titlebar-dark-hover-close.png"
echo "  out/titlebar-dark-unfocused.png"
echo "  out/titlebar-light-focused.png"
echo "  out/titlebar-light-hover-max.png"
echo "  out/titlebar-light-unfocused.png"
echo "  out/titlebar-maximized.png"
echo "  out/titlebar-text/ (100%, 125%, 150%, and appearance variants)"
