"""Measure the Studio client's CSS boxes against the exact native viewport."""
import importlib.util
import json
import subprocess
import sys
import tempfile
from pathlib import Path

shared = importlib.util.spec_from_file_location("studio", Path(__file__).with_name("compare-launcher.py"))
studio = importlib.util.module_from_spec(shared)
shared.loader.exec_module(studio)
design, fonts, chrome, out = map(Path, sys.argv[1:5])
# The compositor owns the SSD. Pin only the client containing block so CSS
# border rounding on the outer window cannot change the input viewport.
studio.INJECT_HEAD += """<style>
#win-editor .ev {position:relative!important;
 width:1182px!important;height:716px!important;flex:none!important}
</style>"""
common = {"bar": ".ev-bar", "editor.menu.open": ".ev-bar [data-act=open]",
          "editor.menu.new": ".ev-bar [data-act=new]", "editor.more": ".ev-bar [data-act=more]"}
home = {"home": ".ev-home", **{f"editor.home.0.{i}": f".ev-home [data-act={action}]"
                                for i,action in enumerate(["new","open","quick"])}}
active = {"editor.sidebar": ".ev-side", "path": ".ev-source .ev-path", "source": ".ev-edit",
          "numbers": ".ev-numbers", "status": ".ev-status", "editor.quick": ".ev-group [data-act=quick]",
          **{"editor.status."+name: f".ev-status [data-act={name}]"
             for name in ("goto","indent","encoding","eol","language","wrap","zoom")}}
scenes = {"blank": common|home, "split": common|active|{"preview": ".ev-paper"},
          "encoding": common|active|{"editor.card": ".ev-pop"},
          "goto": common|{"editor.card": ".ev-card", "editor.input.Field": ".ev-card input",
                          "editor.dialog.0": ".ev-actions [data-act=cancel]",
                          "editor.dialog.1": ".ev-actions [data-act=accept]"},
          "quick": common|{"editor.card": ".ev-quick", "editor.input.Field": ".ev-quick input",
                           "editor.browse": ".ev-browse", "editor.result.0": ".ev-results button:first-child",
                           "editor.result.6": ".ev-results button:nth-child(7)"},
          "replace": common|{"find": ".ev-find", "editor.expand": "[data-act=expand]",
                             "editor.input.Query": "#ev-query", "editor.input.Replacement": "#ev-replacement",
                             "editor.replace.one": "[data-act=one]", "editor.replace.all": "[data-act=all]",
                             "editor.nav.2": "[data-act=hideFind]", "source": ".ev-edit"}}
studio.INJECT_BODY = """<script>
(async () => {
 const scene = new URLSearchParams(location.search).get('editorReview');
 while (!document.body.dataset.editorReady) await new Promise(r=>setTimeout(r,20));
 await document.fonts.ready;
 const ev = document.querySelector('.ev');
 const origin = ev.getBoundingClientRect();
 const boxes = {};
 for(const [name,sel] of Object.entries(MAPPING[scene])) {
    const e = ev.querySelector(sel);
    if (!e) throw Error(sel);
    const b = e.getBoundingClientRect();
    boxes[name]=[b.left-origin.left,b.top-origin.top,b.width,b.height];
 }
 const digits=[];
 if(scene==='encoding'){
   const status=ev.querySelector('.ev-status');
   const probe=document.createElement('span');
   probe.style='position:absolute;white-space:pre;width:max-content';
   status.appendChild(probe);
   for (const parent of [status,ev]) for (const size of [1,1.25,1.5]){
     probe.style.fontSize=(parseFloat(getComputedStyle(parent).fontSize)*size)+'px';
     digits.push([Math.round(parseFloat(probe.style.fontSize)*100),Array.from('0123456789-',d=>{
       probe.textContent=d;
       return Math.round(probe.getBoundingClientRect().width*devicePixelRatio);
     })]);
   }
   probe.remove();
 }
 const font=getComputedStyle(ev.querySelector('button'));
 await fetch('/__bounds?theme='+scene,{method:'POST',body:JSON.stringify({
    digits, boxes, origin:[origin.left,origin.top,origin.width,origin.height], numeric:font.fontVariantNumeric
 })});
})();
</script>""".replace("MAPPING",json.dumps(scenes))


def capture(scene, scale, dest):
    shot = dest.with_suffix(".png")
    with tempfile.TemporaryDirectory() as profile:
        url = f"http://127.0.0.1:{port}/prototype.html?present=1&clean=1&dockReview=1&editorReview={scene}&theme=dark"
        with dest.with_suffix(".log").open("w") as log:
            subprocess.run([str(chrome),f"--user-data-dir={profile}","--disable-gpu","--disable-lcd-text",
                "--disable-background-networking","--hide-scrollbars","--window-size=1440,900",
                f"--force-device-scale-factor={scale}","--virtual-time-budget=3500",f"--screenshot={shot}",url],
                stdout=log,stderr=subprocess.STDOUT,check=True,timeout=30)
    data=collected.pop(scene)
    dest.with_suffix(".json").write_text(json.dumps(data,indent=2))
    x,y,w,h=data["origin"]
    assert abs(w-1182)<.01 and abs(h-716)<.01, data["origin"]
    subprocess.run(["convert", str(shot), "-crop",
                    f"{round(w*scale)}x{round(h*scale)}+{round(x*scale)}+{round(y*scale)}",
                    "+repage",str(shot)],check=True)
    return data["boxes"]


def compare(scene, factor):
    prefix=out/f"{scene}-dom-{factor}"
    boxes=capture(scene,factor/120,prefix)
    nodes=json.loads((out/f"{scene}-scene-{factor}.json").read_text())
    native={n["name"]: n["bounds"] for n in nodes if n.get("name")}
    for key in scenes[scene]:
        if key not in boxes or sum(n.get("name") == key for n in nodes) != 1:
            raise ValueError(f"{scene}-{factor}: missing or ambiguous control {key}")
    errors={}
    for key, box in boxes.items():
        b=native[key]
        actual=[b["left"],b["top"],b["right"]-b["left"],b["bottom"]-b["top"]]
        errors[key]=[round(a-v,4) for a,v in zip(actual,box,strict=True)]
    maximum=max(abs(x) for err in errors.values() for x in err)
    result={"errors":errors,"max":maximum}
    if scene=="blank":
        w,h=round(1182*factor/120),round(716*factor/120)
        de=studio.ciede2000(studio.load_rgb(prefix.with_suffix(".png"),w,h),
                            studio.load_rgb(out/f"{scene}-native-{factor}.png",w,h))
        studio.write_heatmap(de,out/f"delta-{factor}.png")
        result.update(mean=float(de.mean()),p99=float(studio.np.percentile(de,99)))
    print(scene,factor,"max",maximum,{k:v for k,v in errors.items() if max(map(abs,v))>.5},flush=True)
    return result


def digit_metrics():
    # Chrome and SkParagraph differ in how hinted Inter digits apply tnum.
    # Record the font advances independently from any actual UI copy.
    rows=["// Generated by scripts/compare-editor.py from Studio Inter tabular digits.",
          "// (font size in hundredths, output scale in 120ths, physical advances for 0..9 and minus)",
          "pub const DIGITS: &[(u16, u32, [u8; 11])] = &["]
    for factor in (120,150,180,240):
        data=json.loads((out/f"encoding-dom-{factor}.json").read_text())
        if len(data["digits"]) != 6 or data["numeric"] != "tabular-nums":
            raise ValueError("Incomplete Studio font profile")
        for size,digits in data["digits"]:
            rows.append(f"    ({size}, {factor}, {digits}),")
    return "\n".join(rows+["];",""])


collected={}
httpd,port=studio.start_server(design,fonts,collected)
try:
    table=Path("crates/aurora-ui/src/widgets/chrome/digits.rs")
    if "--write" in sys.argv:
        for factor in (120,150,180,240):
            capture("encoding",factor/120,out/f"encoding-dom-{factor}")
        table.write_text(digit_metrics())
        sys.exit(0)
    report={f"{scene}-{s}":compare(scene,s) for scene in scenes for s in (120,150,180,240)}
    (out/"report.json").write_text(json.dumps(report,indent=2))
    if table.read_text()!=digit_metrics():
        sys.exit("Studio typography changed. Review and run just editor-metrics.")
finally:
    httpd.shutdown()
if any(row["max"]>.5 for row in report.values()):
    sys.exit("Studio geometry exceeds 0.5 logical px. Inspect report.json.")
