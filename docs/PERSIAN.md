# راهنمای فارسی MILI

MILI یک محیط توسعه محلی و هوشمند برای لینوکس است. هدف آن فقط تغییر ظاهر ترمینال نیست؛ بلکه می‌خواهد تاریخچه قابل جست‌وجو، حافظه محلی، تحلیل خطا، پیشنهادهای هوشمند و ابزارهای صوتی را در یک هسته قابل توسعه جمع کند.

## نصب

پیش‌نیازها در اوبونتو:

~~~bash
sudo apt update
sudo apt install -y build-essential curl gzip ffmpeg alsa-utils zsh
~~~

ساخت و نصب:

~~~bash
cargo test --locked
cargo build --release --locked
install -Dm755 target/release/mx "$HOME/.local/bin/mx"
~~~

## تبدیل گفتار به متن

ابتدا مدل فارسی را فقط یک‌بار دانلود کن:

~~~bash
mx speech install --pack fa
mx speech status
~~~

ضبط از میکروفون برای ۸ ثانیه:

~~~bash
mx listen
mx listen --duration 15
~~~

تبدیل فایل صوتی:

~~~bash
mx transcribe ./voice-note.wav
mx transcribe ./meeting.mp3 --language fa --json
~~~

پردازش با TinyASR به‌صورت محلی انجام می‌شود. فایل صوتی ضبط‌شده توسط MILI ذخیره نمی‌شود و متن تشخیص‌داده‌شده هم خودکار وارد حافظه دستورات نمی‌شود.

## حافظه محلی

~~~bash
mx memory status
mx memory pause
mx memory resume
mx recall "cargo build"
mx why last
mx insights
~~~

پایگاه داده در مسیر زیر قرار دارد:

~~~text
~/.local/share/nexus/memory.db
~~~

## مستندات بیشتر

- [راهنمای اصلی انگلیسی](../README.md)
- [راهنمای گفتار به متن](speech-to-text.md)
- [معماری سیستم](architecture/system-overview.md)
- [حریم خصوصی و امنیت](privacy-and-security.md)
