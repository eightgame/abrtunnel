# راهنمای نصب AbrTunnel

AbrTunnel = هستهٔ **rathole** (TCP + Noise + SMUX) + منیجر **nxl** (پایتون، فقط stdlib).

## پیش‌نیازها

| مورد | مقدار |
|---|---|
| سیستم | لینوکس x86_64 (اوبونتو ۲۰/۲۲/۲۴ · دبیان ۱۱/۱۲) |
| دسترسی | `root` |
| نیازمندی | `python3` ، `curl` ، `systemd` |
| پورت | یک پورت آزاد روی سرور ورودی (پیشنهاد: `4000`) |

> اگه `python3` نبود: `apt update && apt install -y python3 curl`

---

## ۱) نصب (روی **هر دو** سرور) — یک خط

```bash
curl -fsSL https://raw.githubusercontent.com/shahabsahneh/abrtunnel/main/install.sh | bash
```

چه کاری می‌کند؟

1. دانلود و نصب `rathole v0.5.0` در `/usr/local/bin/rathole`
2. نصب منیجر در `/usr/local/bin/nxl` + اسم مستعار `/usr/local/bin/abrtunnel`
3. پایان: `nxl --help`

تست نصب:

```bash
nxl --help
rathole --version
```

### نصب دستی (اگه اسکریپت را نمی‌خواهی)

```bash
# باینری rathole
cd /tmp
curl -fsSLO https://github.com/rathole-org/rathole/releases/download/v0.5.0/rathole-x86_64-unknown-linux-gnu.zip
python3 -c "import zipfile;zipfile.ZipFile('rathole-x86_64-unknown-linux-gnu.zip').extractall('.')"
install -m755 rathole /usr/local/bin/rathole

# منیجر nxl
curl -fsSL -o /usr/local/bin/nxl https://raw.githubusercontent.com/shahabsahneh/abrtunnel/main/nxl.py
chmod 755 /usr/local/bin/nxl
ln -sf /usr/local/bin/nxl /usr/local/bin/abrtunnel
```

---

## ۲) راه‌اندازی — سمت سرور (ورودی)

روی سروری که **IP عمومی‌اش را داری** (مثلاً سرور ایران):

```bash
TOKEN=$(openssl rand -hex 16)
nxl server 4000 $TOKEN socks:1080
```

خروجی:

```
server up on :4000 · services: ['socks:1080']
public key: <PUBLIC-KEY>
→ on the client run: nxl client <ip> 4000 <TOKEN> <PUBLIC-KEY> socks=127.0.0.1:1080
```

- پورت `4000` کنترل تونل است (`0.0.0.0:4000`)
- سرویس `socks:1080` یعنی `127.0.0.1:1080` روی سرور ورودی باز می‌شود و ترافیکش به کلاینت می‌رود
- `TOKEN` و `PUBLIC-KEY` را کپی کن (فقط در کلاینت لازمند)
- سرویس systemd به اسم `abrtunnel` خودکار ساخته و روشن می‌شود

باز کردن پورت در فایروال (اگه UFW داری):

```bash
ufw allow 4000/tcp
```

---

## ۳) راه‌اندازی — سمت کلاینت (خروج/مقصد)

روی سرور دوم (جایی که ترافیک باید از آن خارج شود):

```bash
nxl client <IP-سرور-ورودی> 4000 <TOKEN> <PUBLIC-KEY> socks=127.0.0.1:1080
```

نمونه:

```bash
nxl client 203.0.113.10 4000 a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6 <PUBLIC-KEY> socks=127.0.0.1:1080
```

- `socks=127.0.0.1:1080` آدرس **مقصد محلی** روی کلاینت است؛ `127.0.0.1:1080` یعنی SOCKS داخلیِ xray/WireGuard/…؛ **یا هر سرویسی** مثل `ssh=127.0.0.1:22` یا `web=127.0.0.1:8080`
- چند سرویس با فاصله:

```bash
nxl client <IP> 4000 <TOKEN> <PUBLIC-KEY> socks=127.0.0.1:1080 ssh=127.0.0.1:22 web=127.0.0.1:8080
```

---

## ۴) تست

روی سرور ورودی (ایران):

```bash
# آیا سرویس بالاست؟
systemctl status abrtunnel --no-pager
ss -tlnp | grep -E ':4000|:1080'

# تست واقعی ترافیک از مسیر تونل
curl -s --socks5-hostname 127.0.0.1:1080 https://api.ipify.org    # باید IP سرور خروجی را بدهد
curl -s -o /dev/null -w "%{http_code}\n" --socks5-hostname 127.0.0.1:1080 https://www.gstatic.com/generate_204   # 204
```

سرعت تقریبی:

```bash
curl -o /dev/null -w "%{speed_download} B/s\n" --socks5-hostname 127.0.0.1:1080 \
  "https://speed.cloudflare.com/__down?bytes=10000000"
```

---

## ۵) مدیریت روزمره

```bash
nxl status      # وضعیت سرویس + لاگ کوتاه
nxl logs 50     # ۵۰ خط آخر لاگ
nxl restart
nxl stop
nxl start
nxl delete      # حذف کانفیگ + سرویس
```

فایل‌ها:

```
/root/nxl/tunnel.toml                    کانفیگ
/etc/systemd/system/abrtunnel.service    یونیت systemd
/usr/local/bin/rathole                   هسته
/usr/local/bin/nxl                       منیجر
```

---

## ۶) عیب‌یابی

| مشکل | علت / راه‌حل |
|---|---|
| `nxl: command not found` | نصب را دوباره اجرا کن؛ `echo $PATH` را چک کن (`/usr/local/bin`) |
| `Address already in use` | پورت `4000` مشغول است → پورت دیگری بده: `nxl server 4100 ...` |
| `connection refused` در کلاینت | پورت روی فایروال باز نیست (`ufw allow 4000/tcp` / فایروال ابری) یا سرور ورودی خاموش است |
| `handshake` / `decrypt` error | `TOKEN` یا `PUBLIC-KEY` اشتباه است — کلاینت را با همان‌های خروجی سرور اجرا کن |
| وصل می‌شود ولی اینترنت ندارد | سرویس مقصد روی کلاینت بالا نیست (مثلاً `127.0.0.1:1080` روی کلاینت باید واقعاً باز باشد) |
| بعد از `nxl server` دوباره اجرا شد و کلید عوض شد | هر بار `nxl server` کلید Noise تازه می‌سازد → `PUBLIC-KEY` جدید را در کلاینت بگذار |
| می‌خواهی پورت ۸۰/۴۴۳ را برای پورتِ تونل نگذاری | برای کنترل تونل از پورت غیرمعمول استفاده کن (۴۰۰۰ به بعد) |

لاگ کامل:

```bash
journalctl -u abrtunnel -n 100 --no-pager
```

---

## ۷) حذف

```bash
nxl delete
rm -f /usr/local/bin/nxl /usr/local/bin/abrtunnel /usr/local/bin/rathole
```

---

## نکته امنیتی

- `PUBLIC-KEY` را عمومی نکن؛ `TOKEN` هم مثل رمز است.
- پورت کنترل را در صورت امکان به IP کلاینت محدود کن: `ufw allow from <CLIENT-IP> to any port 4000 proto tcp`
- این تونل خودش رمزنگاری Noise دارد؛ رویش هر سرویسی (VLESS/Reality، Hysteria2، …) بگذار تا لایهٔ دوم امنیتی داشته باشی.
