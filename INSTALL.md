# نصب و راه‌اندازی AbrTunnel (abrtc)

هستهٔ رسمی: **abrtc** — Rust · TCP + Noise (PSK) + مالتی‌پلکس استریم · MIT
(نسخهٔ قدیمی مبتنی بر rathole به `legacy/` منتقل شده و پشتیبانی نمی‌شود.)

## پیش‌نیاز
- لینوکس x86_64 (اوبونتو ۲۰/۲۲/۲۴ · دبیان ۱۱/۱۲) · `root` · `systemd` · `curl`
- یک پورت آزاد برای کنترل تونل (پیش‌فرض 4000)

## نصب (هر دو سرور) — با بررسی sha256
```bash
curl -fsSL https://raw.githubusercontent.com/eightgame/abrtunnel/main/install-core.sh | bash
```
اسکریپت: دانلود به فایل موقت → بررسی `sha256sum` → `install -m755` در `/usr/local/bin/abrtc`.

بررسی: `abrtc --version`

## توکن (مهم!)
توکن را در آرگومان خط فرمان نگذار (در `ps` دیده می‌شود):
```bash
mkdir -p /etc/abrtunnel && chmod 700 /etc/abrtunnel
openssl rand -hex 32 > /etc/abrtunnel/token && chmod 600 /etc/abrtunnel/token
```
یا `ABRT_TOKEN=...` در محیط سرویس.

## سرور (ورودی، مثلاً ایران)
```bash
abrtc server --bind 0.0.0.0:4000 \
  --token-file /etc/abrtunnel/token \
  --service socks=127.0.0.1:1080
```
- `--service NAME=LISTEN` پورت عمومی هر سرویس (یک‌بار در استارت bind می‌شود)
- سرویس systemd نمونه:
```ini
[Unit]
Description=AbrTunnel core server
After=network-online.target
[Service]
ExecStart=/usr/local/bin/abrtc server --bind 0.0.0.0:4000 --token-file /etc/abrtunnel/token --service socks=127.0.0.1:1080
Restart=always
RestartSec=2
LimitNOFILE=65536
NoNewPrivileges=yes
PrivateTmp=yes
[Install]
WantedBy=multi-user.target
```

## کلاینت (خروجی، مثلاً خارج)
```bash
abrtc client --remote <IP-سرور>:4000 \
  --token-file /etc/abrtunnel/token \
  --service socks=127.0.0.1:1080
```
`--service NAME=TARGET`: آدرس مقصدی که ترافیک به آن فرستاده می‌شود (مثلاً socks داخلی xray).

## چند سرویس
```bash
abrtc server --bind 0.0.0.0:4000 --token-file /etc/abrtunnel/token socks=127.0.0.1:1080 web=127.0.0.1:8080
abrtc client --remote IP:4000 --token-file /etc/abrtunnel/token socks=127.0.0.1:1080 web=127.0.0.1:80
```

## گزینه‌ها
```
--token-file FILE | ABRT_TOKEN | --token TOKEN (ناامن)
--version / -V
محدودیت‌ها (ثابت): handshake timeout 10s · idle timeout 75s · max conns 64 ·
                   max streams 256/تونل · max handshake هم‌زمان 16
```

## تست
```bash
curl -s --socks5-hostname 127.0.0.1:1080 https://api.ipify.org   # باید IP خروجی بدهد
curl -s -o /dev/null -w "%{http_code}\n" --socks5-hostname 127.0.0.1:1080 https://www.gstatic.com/generate_204  # 204
```
تست یکپارچهٔ محلی (بدون root):
```bash
bash tests/integration.sh     # ۴ تست: تونل · reconnect پس از kill کلاینت · توکن غلط · بدنهٔ ۵۰۰KB
```

## عیب‌یابی
| مشکل | راه‌حل |
|---|---|
| `Address already in use` | سرویس/پورت مشغول است → پورت دیگر یا سرویس قدیمی را stop کن |
| `connection refused` | فایروال (ufw allow IP) یا سرور ورودی خاموش |
| `decrypt error` | توکن اشتباه (کلاینت و سرور باید یکی باشند) |
| `handshake timeout` | شبکه/فایروال بین دو طرف |
| `idle timeout` | مسیر قطع شده؛ کلاینت خودکار reconnect می‌کند |
| بعد از restart سرور | کانفیگ listenerها یک‌بار bind می‌شوند؛ کلاینت همان توکن را دارد → وصل می‌شود |

## امنیت — نکات مهم
- `NNpsk0` فقط با PSK احراز هویت می‌کند (کلید استاتیک سرور ندارد) → توکن = کلید.
  برای سرویس عمومی، جلوی آن TLS/REALITY بگذار (xray) و توکن را قوی و محرمانه نگه دار.
- پورت کنترل را روی ۴۴۳ نگذار یا (بهتر) پشت TLS/REALITY ببر تا اثر انگشت Noise خام نداشته باشد.
- فایروال: `ufw allow from <IP-کلاینت> to any port 4000 proto tcp`

## حذف
```bash
systemctl disable --now abrtc 2>/dev/null; rm -f /usr/local/bin/abrtc
```
