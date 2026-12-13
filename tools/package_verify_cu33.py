"""Pack a local audit bundle. It contains only the explicit public/synthetic allowlist."""
from pathlib import Path
import sys
import shutil
import zipfile
import json
import hashlib

sys.path.insert(0,str(Path(__file__).resolve().parent))
from evaluate_cu33 import OUT, BOOK, WORK, MODELS, RUNNER, ADD, FINAL, digest, lock_files
from report_cu33 import read


def main():
    results=read(OUT/"summary.json")
    expected=read(BOOK/"freeze.json")["inputs"]
    if results["freeze"]!=digest(BOOK/"freeze.json") or expected!=lock_files():
        raise ValueError("Inputs changed")
    deployment=Path("dist")
    archive=deployment/"Cu-grain-verification-0.4.33.zip"
    stage=archive.with_suffix(".partial")
    loose=FINAL.parent/"RESULTS.html"
    if archive.exists() or loose.exists():
        raise FileExistsError("No overwriting a verification release")
    hashes={}
    with zipfile.ZipFile(stage,"x",zipfile.ZIP_DEFLATED,compresslevel=3) as z:
        def include(path,member):
            key=Path(member).as_posix()
            if key in hashes or key.startswith("/") or ".." in Path(key).parts:
                raise ValueError(key)
            hashes[key]=digest(path)
            z.write(path,key)
        for f in ("summary.json","RESULTS.html","dev-check.json","support.json","reuse-check.json",
                  "probes/contacts.json","device-cpu/tests.json","qa.json","second/manifest.json"):
            include(OUT/f,f)
        for p in (FINAL,FINAL.with_suffix(".json"),ADD):
            include(p,"model/"+p.name)
        for p in (BOOK/"freeze.json",BOOK/"README.md",BOOK/"protocol.md",BOOK/"sources.json",
                  BOOK/"annotations.json",BOOK/"contacts.json",BOOK/"selection.md"):
            include(p,"research/"+p.name)
        include(Path("docs/0.4.33-검증-결과.md"),"검증-결과.md")
        for item in read(BOOK/"sources.json")["fields"].items():
            name,spec=item
            if spec["role"]=="test":
                include(WORK/"stage"/(name+".npz"),"stage/"+name+".npz")
                for tag in ("r3","cu32","cu33"):
                    rel="probes/"+tag+"-"+name+".npz"
                    include(OUT/rel,rel)
        for kind in ("test","original","second"):
            for tag in MODELS:
                if kind!="test" and tag=="photo":
                    continue
                folder=OUT/kind/tag
                result=read(folder/"result.json")
                if result["sha256"]!=expected[MODELS[tag].as_posix()]:
                    raise ValueError("Invalid result "+tag)
                include(folder/"result.json",Path(kind)/tag/"result.json")
                for row in result.get("fields",result.get("rows")):
                    file=row.get("key",row.get("id"))+".npz"
                    include(folder/file,Path(kind)/tag/file)
        for p in sorted((OUT/"second").glob("synthetic-*/image.pgm")):
            for file in ("image.pgm","labels.u32","weak.pgm","roi.pgm","sample.json","uncertain.pgm","voids.pgm"):
                element=p.with_name(file)
                include(element,element.relative_to(OUT))
        for p in [Path(k) for k in expected if k.startswith("tools/")]+[
                 Path("tools")/name for name in ("cu_compare_page.html","report_cu33.py","render_cu33.py",
                 "train_cu_decoder.py","train_cu_route.py","train_cu_interfaces.py","train_cu_cost.py",
                 "train_cu_contours.py","select_cu_decoder.py","package_verify_cu33.py")]:
            include(p,p)
        z.writestr("SHA256.json",json.dumps(hashes,indent=2,ensure_ascii=False))
    with zipfile.ZipFile(stage) as z:
        if set(z.namelist())!=set(hashes)|{"SHA256.json"}:
            raise ValueError("Bad content list")
        for key,value in hashes.items():
            with z.open(key) as f:
                if hashlib.file_digest(f,"sha256").hexdigest()!=value:
                    raise ValueError("Corrupt entry "+key)
    stage.rename(archive)
    shutil.copyfile(OUT/"RESULTS.html",loose)
    paths=[deployment/"Cu-grain-training-0.4.33.zip",archive,deployment/"cu-pad-grain-0.4.33.exe",
           deployment/"Cu-grain-training-0.4.33.cmd",RUNNER,ADD,FINAL,loose]
    with (deployment/"Cu-grain-0.4.33-SHA256.txt").open("x",encoding="utf8") as stream:
        for p in paths:
            stream.write(f"{digest(p)}  {p.relative_to(deployment).as_posix()}\n")
    print(archive,len(hashes)+1,"entries",archive.stat().st_size,"bytes, checksums verified")


if __name__=="__main__":
    main()
