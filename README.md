[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE) [![Release](https://img.shields.io/github/v/release/shahabsahneh/abrtunnel?color=green)](https://github.com/shahabsahneh/abrtunnel/releases)

# AbrTunnel

A one-line reverse tunnel: **rathole core (TCP + Noise + SMUX)** + `nxl` manager (Python, stdlib).
Free, MIT, no license server, no account. Works on any RFC1920/22… no — on any Linux box.

## Documentation

- 📖 [راهنمای کامل نصب (فارسی)](INSTALL.md)

## Install (both servers)

```bash
curl -fsSL https://raw.githubusercontent.com/shahabsahneh/abrtunnel/main/install.sh | bash
```

It installs `/usr/local/bin/rathole` (v0.5.0) and `/usr/local/bin/abrtunnel` (= `nxl`).

## Quick start

Server (Iran / entry):
```bash
TOKEN=$(openssl rand -hex 16)
nxl server 4000 $TOKEN socks:1080      # prints: public key
```

Client (foreign / exit):
```bash
nxl client <IRAN-IP> 4000 $TOKEN <PUBLIC-KEY> socks=127.0.0.1:1080
```

`nxl status | logs [n] | restart | stop | delete`

## How it works

user -> entry :1080 -> rathole (Noise) -> client -> local endpoint (e.g. xray socks 127.0.0.1:1080) -> internet

- `server` binds `0.0.0.0:4000` (control) + `127.0.0.1:1080` (the exposed service)
- `client` connects from the far side (reverse tunnel) with a fresh Noise keypair every `server`
- systemd unit `abrtunnel.service` on both sides, auto-restart
