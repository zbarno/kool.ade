#!/usr/bin/env python3
"""Offline PR provider for the rootless Feature test. Read real refs from its bare Git repo."""
import json
from pathlib import Path
import subprocess
import sys

root = Path(__file__).resolve().parent.parent
args = sys.argv[1:]
repository = "github.com/fixture/feature-workflow"
url = "https://" + repository + "/pull/1"
saved = root / "fixture-pr.json"

def arg(name):
    return args[args.index(name) + 1]

def revision(branch):
    return subprocess.check_output(
        ["git", "--git-dir", str(root / "fixture.git"), "rev-parse", "refs/heads/" + branch],
        text=True,
    ).strip()

if args[:1] != ["pr"] or arg("--repo") != repository:
    sys.exit(2)
if args[1] == "create":
    with (root / "create-calls").open("a") as calls:
        calls.write("create\n")
    head, base = arg("--head"), arg("--base")
    assert base == "main" and head.startswith("koolade/") and revision(head) != revision(base)
    record = dict(url=url, state="OPEN", number=1, headRefName=head, baseRefName=base,
                  isCrossRepository=False, mergedAt=None, title=arg("--title"),
                  body=Path(arg("--body-file")).read_text())
    with saved.open("x") as out:
        json.dump(record, out)
    if (root / "lose-create-response").exists():
        sys.exit(1)
    print(url)
elif args[1] == "list":
    record = json.loads(saved.read_text()) if saved.exists() and not (root / "delay-list").exists() else None
    print(json.dumps([record] if record and record["headRefName"] == arg("--head")
                     and record["baseRefName"] == arg("--base") else []))
elif args[1] == "view" and args[2] in (url, "1"):
    record = json.loads(saved.read_text())
    record.update(headRefOid=revision(record["headRefName"]), baseRefOid=revision(record["baseRefName"]))
    fields = arg("--json").split(",")
    if "statusCheckRollup" in fields:
        assert args[2] == "1"
        with (root / "hosted-check-queries").open("a") as calls:
            calls.write("observe\n")
        record["statusCheckRollup"] = [dict(__typename="CheckRun", status="IN_PROGRESS", conclusion="")]
    print(json.dumps({key: record[key] for key in fields}))
else:
    sys.exit(2)
