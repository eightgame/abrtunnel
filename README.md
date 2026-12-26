# AbrTunnel

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Release](https://img.shields.io/github/v/release/eightgame/abrtunnel?color=green)](https://github.com/eightgame/abrtunnel/releases)

**تونل معکوس (reverse tunnel) با هستهٔ Rust خودمان: `abrtc`** — TCP + Noise (PSK) + مالتی‌پلکس استریم، یک دستور برای هر طرف.

```
┌──────────────┐   TCP + Noise_NNpsk0 (رمزنگاری‌شده)   ┌──────────────────┐
│ سرور ورودی   │ ◄───────  تونل معکوس (4000)  ───────  │  سرور خروجی      │
│ (ایران)      │                                       │  (خارج)          │
│ :1080 socks  │ ────────  استریم‌های mux  ──────────►  │ 127.0.0.1:1080   │
└──────────────┘                                       └──────────────────┘
```

## قابلیت‌ها (وضعیت واقعی v0.3.0)
- 🔐 **Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s** — توکن مشترک به‌صورت PSK (بدون گواهی/TLS)
- 🧵 **مالتی‌پلکس استریم** — فریم `[type u8][stream_id u32][payload]` · OPEN/DATA/FIN/PING
- 🎯 **چند سرویس هم‌زمان** با یک تونل (`socks:1080 web:8080 ...`)
- ♻️ **reconnect خودکار** کلاینت (۲ ثانیه) + listener سرویس‌ها یک‌بار bind می‌شود (پس از قطع کلاینت نمی‌میرد)
- 🛡️ **محدودیت‌ها**: handshake timeout 10s · idle timeout 75s · max 64 اتصال · max 256 استریم · max 16 handshake هم‌زمان
- 🎭 **padding تصادفی** روی DATA (۰..۸ بایت، RNG از `/dev/urandom`) · keepalive با jitter (۱۸..۲۸ ثانیه)
- 🧰 **نصب یه‌خطی با بررسی sha256** · توکن از فایل (`--token-file`) یا env (نه در argv)
- ⚡ **سرعت**: تست واقعی روی مسیر ایران↔استانبول: ۴.۷–۱۱ MB/s (گلوگاه شبکه)
- 📦 باینری ~۱MB · وابستگی فقط libc · MIT

## نصب
```bash
curl -fsSL https://raw.githubusercontent.com/eightgame/abrtunnel/main/install-core.sh | bash
```
راهنمای کامل: [INSTALL.md](INSTALL.md)

## شروع سریع
```bash
# توکن (در فایل، نه در آرگومان)
mkdir -p /etc/abrtunnel && chmod 700 /etc/abrtunnel
openssl rand -hex 32 > /etc/abrtunnel/token && chmod 600 /etc/abrtunnel/token

# سرور (ورودی)
abrtc server --bind 0.0.0.0:4000 --token-file /etc/abrtunnel/token --service socks=127.0.0.1:1080

# کلاینت (خروجی)
abrtc client --remote <IP-سرور>:4000 --token-file /etc/abrtunnel/token --service socks=127.0.0.1:1080
```
تست: `curl -s --socks5-hostname 127.0.0.1:1080 https://api.ipify.org` · تست یکپارچه: `bash tests/integration.sh`

## ساخت از سورس
```bash
cd core && cargo build --release     # → core/target/release/abrtc
```

## ساختار ریپو
```
core/          هستهٔ Rust (abrtc) — src/main.rs
tests/         تست یکپارچهٔ محلی (integration.sh)
install-core.sh نصب‌کننده با sha256
legacy/        نسخهٔ قدیمی مبتنی بر rathole (nxl) — فقط مرجع، پشتیبانی نمی‌شود
```

## محدودیت‌ها (صادقانه)
- هندشیک فقط PSK دارد (کلید استاتیک سرور ندارد) → احراز هویت سرور فقط با توکن است؛
  برای سرویس عمومی جلوی آن TLS/REALITY بگذار.
- پوشش DPI (TLS/REALITY/WS) و padding bucket/MTU، dummy frames، multi-path/failover، IPv6 و health endpoint هنوز نیست.
- یک اتصال TCP (reconnect خودکار هست ولی مسیر جایگزین ندارد).

## نقشهٔ راه
| نسخه | قابلیت | وضعیت |
|---|---|---|
| v0.1.0 | ابزار اولیه (rathole + nxl) | ✅ (legacy/) |
| v0.2.x | هستهٔ Rust abrtc: Noise PSK + mux + padding | ✅ منتشر شد |
| v0.3.0 | timeouts/limits · token-file · OS RNG · half-close · تست یکپارچه · installer sha256 | ✅ |
| v0.4 | TLS/REALITY wrapper · padding bucket · multi-path/failover · IPv6 · health | 🚧 |

## لایسنس
MIT — [LICENSE](LICENSE). اعتبار اولیهٔ الگو: پروژهٔ rathole (که در `legacy/` استفاده می‌شد).
