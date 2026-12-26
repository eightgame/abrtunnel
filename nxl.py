#!/usr/bin/env python3
"""nxl - Netrix-lite manager: rathole (TCP+Noise) tunnel, one command per side.

Usage:
  nxl server <port> <token> [services...]        # run on the Iran side
  nxl client <iran-ip> <port> <token> <public-key> <name>=<host:port> [...]
  nxl status | start | stop | logs [n] | delete
Services are local endpoints on the client side (e.g. socks=127.0.0.1:1080).
"""
import json
import os
import re
import subprocess
import sys

BASE = "/root/nxl"
CFG = f"{BASE}/tunnel.toml"
UNIT = "/etc/systemd/system/abrtunnel.service"
BIN = "/usr/local/bin/rathole"
SVC = "abrtunnel"


def sh(cmd):
    return subprocess.run(cmd, shell=True, capture_output=True, text=True).stdout.strip()


def write(cfg_text):
    os.makedirs(BASE, exist_ok=True)
    open(CFG, "w").write(cfg_text)
    unit = f"""[Unit]
Description=nxl tunnel ({SVC})
After=network-online.target
[Service]
ExecStart={BIN} {CFG}
Restart=always
RestartSec=3
[Install]
WantedBy=multi-user.target
"""
    open(UNIT, "w").write(unit)
    sh("systemctl daemon-reload; systemctl enable --now abrtunnel >/dev/null 2>&1; systemctl restart abrtunnel")


def genkey():
    out = sh(f"{BIN} --genkey")
    priv = re.search(r"Private Key:\s*\n\s*(\S+)", out)
    pub = re.search(r"Public Key:\s*\n\s*(\S+)", out)
    if not priv or not pub:
        sys.exit("cannot generate key")
    return priv.group(1), pub.group(1)


def server(args):
    port, token = args[0], args[1]
    svcs = args[2:] or ["socks:1080"]
    priv, pub = genkey()
    lines = [f'[server]', f'bind_addr = "0.0.0.0:{port}"', f'default_token = "{token}"', '',
             '[server.transport]', 'type = "noise"', '', '[server.transport.noise]',
             f'local_private_key = "{priv}"', '']
    for s in svcs:
        name, _, p = s.partition(":")
        lines += [f'[server.services.{name}]', f'bind_addr = "127.0.0.1:{p or 1080}"', '']
    write("\n".join(lines))
    print(f"server up on :{port} · services: {svcs}\npublic key: {pub}")
    print("→ on the client run: nxl client <ip> %s %s %s %s" %
          (port, token, pub, " ".join(f"{s.split(':')[0]}=127.0.0.1:{s.split(':')[1] if ':' in s else 1080}" for s in svcs)))


def client(args):
    ip, port, token, pub, *svcs = args
    lines = ['[client]', f'remote_addr = "{ip}:{port}"', f'default_token = "{token}"', '',
             '[client.transport]', 'type = "noise"', '', '[client.transport.noise]',
             f'remote_public_key = "{pub}"', '']
    for s in svcs:
        name, _, addr = s.partition("=")
        lines += [f'[client.services.{name}]', f'local_addr = "{addr or "127.0.0.1:1080"}"', '']
    write("\n".join(lines))
    print(f"client up → {ip}:{port} · services: {svcs}")


def main():
    if len(sys.argv) < 2:
        print(__doc__); return
    cmd, args = sys.argv[1], sys.argv[2:]
    if cmd == "server":
        server(args)
    elif cmd == "client":
        client(args)
    elif cmd in ("start", "stop", "restart"):
        sh(f"systemctl {cmd} abrtunnel"); print(sh("systemctl is-active abrtunnel"))
    elif cmd == "status":
        print("service:", sh("systemctl is-active abrtunnel"))
        print(sh(f"journalctl -u abrtunnel -n 5 --no-pager | tail -5"))
    elif cmd == "logs":
        print(sh(f"journalctl -u abrtunnel -n {args[0] if args else 40} --no-pager"))
    elif cmd == "delete":
        sh(f"systemctl disable --now abrtunnel 2>/dev/null; rm -f {UNIT} {CFG}; systemctl daemon-reload")
        print("deleted")
    else:
        print(__doc__)


if __name__ == "__main__":
    main()
