# Running a node

How to run `scarecrowd` as a service on a Linux server. Nothing here is
needed to try a node: for that, start `scarecrowd` in a terminal.

## What it needs

- x86-64 Linux with systemd, 2 GB of memory and 2 processor cores. Mining
  needs about 2.5 GB of free memory more.
- A clock that is right. A node refuses shares and blocks too far from its
  own time.
- TCP port 28280 open to the internet, if other nodes are to reach it. A node
  behind a home router works without, through the connections it opens itself.

## Mining and the seeds

A miner works only while its node has a peer on the network: shares mined
without one are lost. A new node finds its first peers through the two seeds.
If both seeds are down, a node that knows no other node waits, and a miner on
it pauses until a seed or another peer is back. That is better than mining a
chain of its own that is thrown away later. Every node with port 28280 open is
one more node that others can find, so the network depends less on the seeds.

## The program and its user

Verify the release first, as the README describes. Then:

```
sudo install -m 755 scarecrowd scarecrow-cli /usr/local/bin/
sudo useradd --system --home-dir /nonexistent --shell /usr/sbin/nologin scarecrowd
```

## The clock

Any time service does. With chrony:

```
sudo apt install chrony
chronyc tracking
```

`Leap status: Normal` means the clock is in step.

## The service

Copy [`scarecrowd.service`](scarecrowd.service) to
`/etc/systemd/system/scarecrowd.service`, and
[`journald@scarecrow.conf`](journald@scarecrow.conf) to
`/etc/systemd/`. Then:

```
sudo systemctl daemon-reload
sudo systemctl enable --now scarecrowd
sudo systemctl status scarecrowd
```

The service runs as its own user, starts again if it fails, and may write
only to its data directory, `/var/lib/scarecrowd`. Its RPC listens on
loopback only, and it does not mine.

## The logs

The node logs to standard error, which systemd keeps in a journal of its own.
The journal replaces its oldest files once it holds 200 MB or 30 days.

```
sudo journalctl --namespace=scarecrow --unit=scarecrowd --follow
```

The logs name peers by their peer ID and never hold the path of the data
directory.

## Asking the node

The RPC takes the token in the data directory, which only the service's user
may read:

```
sudo sh -c 'curl -s -H "Authorization: Bearer $(cat /var/lib/scarecrowd/testnet/rpc-cookie)" \
    -H "Content-Type: application/json" \
    -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"get_info\"}" http://127.0.0.1:28281'
```

`syncing` turns `false`, and `peers` is above 0, once the node has caught up.

## A server with more than one address

By default the node listens on every IPv4 address, and its connections leave
from the server's main one. `--listen <ip:port>` with one address keeps the
node to it: it listens there only, and every connection it opens leaves from
that address or not at all.

The same goes for IPv6. A node whose `--listen` names an IPv4 address, and
that has no IPv6 listen address, makes no IPv6 connections, so the server's
IPv6 address never shows. Without `--listen`, or with `--listen
0.0.0.0:28280`, the node accepts no IPv6 connections but may open one to a
peer that has an IPv6 address.

Set it with `sudo systemctl edit scarecrowd`:

```
[Service]
ExecStart=
ExecStart=/usr/local/bin/scarecrowd --data-dir /var/lib/scarecrowd/testnet --listen 192.0.2.1:28280
```

Other services of the server may still answer on that address, if they
listen on every address. `ss -ltn` lists them: those on `0.0.0.0`, `*` or
`[::]` do. A firewall rule, or an address in each service's own settings,
keeps them off it.

## A new version

Install the new binary over the old one and run
`sudo systemctl restart scarecrowd`. If the release notes say the test
network was reset, stop the service and delete `/var/lib/scarecrowd/testnet`
before starting it again.

If the log says "The network has moved on to rules this version doesn't know.
Get the newest release.", do this at once. The node can't follow the chain any
more. What it mines is lost, and after about 2 hours its miner stops by itself.
