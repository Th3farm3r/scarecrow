"""Checks the GitHub workflows for what the release files may come from.

- Every action is pinned by the full hash of a commit. A tag can be moved.
- A job that builds release files takes no tool from `actions/setup-node`,
  which nothing checks: the build fetches Node.js itself, by its checksum.
- Release files are kept only from runs whose checks all passed, and never
  from a pull request: their upload comes after every other step of its job,
  without `if: always()`, and only for pushes or runs started by hand.
  Pictures and logs for finding a fault may be kept from any run, under a
  name that begins with "pictures-".

    python3 -I ci/check-workflows.py [workflow files, default: .github/workflows/*.yml]
"""

import glob
import re
import sys

import yaml

PINNED = re.compile(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_./-]+@[0-9a-f]{40}$")
UPLOAD = "actions/upload-artifact@"
BUILDS = re.compile(r"release/build[-a-z]*\.sh")
ANY_RESULT = re.compile(r"always\(\)|failure\(\)|cancelled\(\)")
NOT_FROM_PULL_REQUESTS = "github.event_name != 'pull_request'"


def triggers(workflow):
    # YAML 1.1 reads the key `on` as true.
    on = workflow.get("on", workflow.get(True))
    if isinstance(on, str):
        return {on}
    return set(on or [])


def is_pictures(step):
    name = str((step.get("with") or {}).get("name", ""))
    return name.startswith("pictures-")


def check(path):
    faults = []
    with open(path, encoding="utf-8") as file:
        workflow = yaml.safe_load(file)
    pull_requests = bool({"pull_request", "pull_request_target"} & triggers(workflow))
    for job_name, job in (workflow.get("jobs") or {}).items():
        steps = job.get("steps") or []
        where = f"{path}: job {job_name}"
        builds = any(BUILDS.search(str(step.get("run", ""))) for step in steps)
        for index, step in enumerate(steps):
            uses = step.get("uses")
            if uses is None:
                continue
            if not uses.startswith("./") and not PINNED.match(uses):
                faults.append(f"{where}: {uses} is not pinned by a commit's hash")
            if builds and uses.startswith("actions/setup-node@"):
                faults.append(f"{where}: builds release files with Node.js from setup-node, unchecked")
            if not uses.startswith(UPLOAD) or is_pictures(step):
                continue
            condition = str(step.get("if", ""))
            name = step.get("name", uses)
            if ANY_RESULT.search(condition):
                faults.append(f"{where}: '{name}' keeps release files from a run that failed ({condition})")
            if pull_requests and NOT_FROM_PULL_REQUESTS not in condition:
                faults.append(f"{where}: '{name}' keeps release files from pull requests")
            later = [s.get("name", s.get("uses", s.get("run", "")))
                     for s in steps[index + 1:]
                     if not (str(s.get("uses", "")).startswith(UPLOAD))]
            if later:
                faults.append(f"{where}: '{name}' keeps release files before these steps have passed: {later}")
    return faults


def main():
    paths = sys.argv[1:] or sorted(glob.glob(".github/workflows/*.yml"))
    faults = [fault for path in paths for fault in check(path)]
    for fault in faults:
        print(fault, file=sys.stderr)
    if faults:
        sys.exit(1)
    print(f"{len(paths)} workflows: actions pinned, release files only from passed runs")


main()
