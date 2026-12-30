# Değişiklikler / Changelog

## 0.10.0

- **Bu bilgisayarı tara:** klasör seçmeden bütün bilgisayarı tarar, dosyaların kaç yerde durduğunu gösterir. Windows,
  programlar ve program verileri (AppData) atlanır. USB diskleri kendin eklersin.
- **Önemsiz dosyaları gizle:** derleme çıktıları, önbellek ve geçici dosyalar artık listelerde görünmez. Bir tıkla geri
  gelir. "Silebilir miyim?" sorusunda her dosya yine hesaba katılır.

Güncellemek için `lastcopy-kurulum.exe` dosyasını indirip çalıştır ve "Yeniden kur" de. Kayıtların kalır.

Scan the whole computer with one click, without choosing folders, and hide files made by programs (build output, caches,
temporary files). Whether a disk can be wiped still depends on every file. To update, download and run
`lastcopy-kurulum.exe` and choose "Install again".

## 0.9.2

- Tarama hızlandı: SSD'de aynı anda daha çok dosya okunur, dahili mekanik diskte tek tek okunur.
- Büyük bir dosya artık diğerlerini bekletmez.
- Yaklaşık kalan süre gösterilir.

Güncellemek için `lastcopy-kurulum.exe` dosyasını indirip çalıştır ve "Yeniden kur" de. Kayıtların kalır, yarım kalan
tarama devam eder.

Faster scans, and the time left is shown. To update, download and run `lastcopy-kurulum.exe` and choose "Install again".

## 0.9.1

İlk herkese açık deneme sürümü.

- Tek kopyası olan dosyaları bulur, "bu diski silebilir miyim?" sorusunu yanıtlar.
- Aynı dosyaları gösterir, bir diski yedeğiyle karşılaştırır.
- Klasör yapısını koruyarak yedekler, yarım kalırsa devam eder.
- Koruma kuralları ve sağlık kontrolü.
- Bozuk dosyanın yerine sağlam kopyası konunca uyarı artık kalkıyor.

**Kurmak için** `lastcopy-kurulum.exe` dosyasını indirip çalıştır (Windows 10 ve 11, 64 bit). Dosya henüz imzalı değil,
Windows "bilinmeyen yayımcı" uyarısı gösterebilir. Deneme sürümüdür, önce önemsiz dosyalarla dene.

First public test release. Download and run `lastcopy-kurulum.exe` (64-bit Windows 10 and 11). It is not signed yet,
so Windows may warn about an unknown publisher. Try it on unimportant files first.
