# Security

Scarecrow phase 1 is an experimental test network. Its coins have no value,
and the network may be reset.

## Reporting a problem

Write to `thefarm3r@proton.me`. Please do not open a public issue for
anything that could be used against a running node, the network or a wallet.

Say what is wrong, which version or commit it is in, and how to make it
happen. Leave out anything about yourself that you would rather not share.

## What counts

- A way to make a node accept an invalid block, share or transaction, or
  refuse a valid one, or to make two nodes disagree.
- A way to crash a node from the network, or to make it use memory, disk or
  processor time without limit.
- A way to spend from an account, or to read a key, without its passphrase.
- A way for a web site or another user of the computer to reach a node's
  full RPC.
- A release that does not match its source, or a signature that should not
  verify and does.
- Anything in the repository, the binaries or the logs that gives away who or
  where an operator is.

Only the newest release is supported.
