"""Catch-up of a fresh node from one peer on the same computer, idle and busy.

    ahead.py <node before> <node after>

The chain comes from the test network once, with the first program.
"""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request

before, after = sys.argv[1:3]
work = tempfile.mkdtemp()
threads = os.cpu_count()


def start(program, folder, port, *more, env=None):
    log = open(folder + ".log", "w")
    return subprocess.Popen(
        [program, "--data-dir", folder, "--listen", f"127.0.0.1:{port}"]
        + ["--rpc-bind", f"127.0.0.1:{port + 1}", *more],
        stdout=log,
        stderr=subprocess.STDOUT,
        env={**os.environ, **(env or {})},
    )


def ask(folder, port, method):
    cookie = open(folder + "/rpc-cookie").read().strip()
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": {}})
    request = urllib.request.Request(
        f"http://127.0.0.1:{port + 1}",
        body.encode(),
        {"Content-Type": "application/json", "Authorization": "Bearer " + cookie},
    )
    return json.loads(urllib.request.urlopen(request, timeout=30).read())["result"]


def height(folder, port):
    return ask(folder, port, "get_info")["best_share"]["height"]


def fetch_chain():
    folder = work + "/chain"
    os.makedirs(folder)
    node = start(before, folder, 28400)
    began = time.time()
    while time.time() - began < 3600:
        time.sleep(2)
        try:
            info, peers = ask(folder, 28400, "get_info"), ask(folder, 28400, "get_peers")
        except Exception:
            continue
        top = max([peer["block_height"] or 0 for peer in peers] or [0])
        if top and info["best_block"]["height"] >= top and not info["syncing"]:
            break
    else:
        sys.exit("the chain did not come")
    time.sleep(5)
    node.kill()
    node.wait()
    print("the chain is here after", round(time.time() - began), "s", flush=True)
    return folder + "/chain.redb"


def measure(chain, label, program, busy, workers):
    folder = tempfile.mkdtemp(dir=work)
    os.makedirs(folder + "/seed")
    os.makedirs(folder + "/fresh")
    shutil.copy(chain, folder + "/seed/chain.redb")
    seed = start(before, folder + "/seed", 28410, "--seed", "/ip4/127.0.0.1/tcp/1")
    top = None
    while top is None:
        time.sleep(0.5)
        try:
            top = height(folder + "/seed", 28410)
        except Exception:
            pass
    loops = []
    if busy:
        loops = [
            subprocess.Popen([sys.executable, "-c", "while True: pass"])
            for _ in range(threads)
        ]
        time.sleep(3)
    began = time.time()
    fresh = start(
        program,
        folder + "/fresh",
        28420,
        "--seed",
        "/ip4/127.0.0.1/tcp/28410",
        env={"CATCH_UP": str(workers)} if workers else None,
    )
    seconds = None
    while time.time() - began < 2400:
        time.sleep(0.5)
        try:
            if height(folder + "/fresh", 28420) >= top:
                seconds = round(time.time() - began, 1)
                break
        except Exception:
            pass
    for process in [fresh, seed, *loops]:
        process.kill()
        process.wait()
    result = {"build": label, "busy": busy, "workers": workers or "default"}
    print(json.dumps({**result, "threads": threads, "shares": top, "seconds": seconds}), flush=True)


chain = fetch_chain()
for _ in range(2):
    for busy, workers in [(False, None), (True, None), (True, 16)]:
        for label, program in [("before", before), ("after", after)]:
            measure(chain, label, program, busy, workers)
