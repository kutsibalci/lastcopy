# lastcopy

**Find the files you have only one copy of, before a disk dies.**
lastcopy never changes, moves or deletes your files. It writes only when you
make a backup, and then only adds copies to the folder you chose.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/dark.png">
  <img src="docs/light.png" alt="lastcopy, tek kopyası olan dosyaları gösteriyor">
</picture>

**Durum / Status:** 0.9, deneme sürümü. Önce önemsiz dosyalarla dene. / Early version, try it on unimportant files first.

## Türkçe

lastcopy bilgisayarındaki ve harici disklerindeki dosyaları içeriğine göre karşılaştırır ve şunları yanıtlar:

- Hangi dosyalarımın tek kopyası var?
- Bu diskte taranan her şeyin başka bir diskte kopyası var mı?
- Aynı dosya kaç yerde duruyor?
- Bir diskin yedeğinde ne eksik, ne değişmiş?
- Dosyalarım koyduğum kurala uygun korunuyor mu? ("Fotoğraflarım en az 2 diskte, farklı yerlerde")
- Bir dosya sessizce bozulmuş mu, sağlam kopyası nerede?

İstersen eksikleri klasör yapısını bozmadan yedekler: her dosyadan 1 adet veya birebir kopya.

### Windows'a kurma

`lastcopy-kurulum.exe` dosyasını çalıştır. Yönetici izni istemez, yalnızca senin hesabına kurar. Zaten kuruluysa
aynı dosya "Yeniden kur" ve "Kaldır" seçeneklerini gösterir. Windows'taki Ayarlar › Uygulamalar listesinden de kaldırabilirsin.
Kaldırırken kayıtların (disk listesi, kurallar) ayrıca işaretlemezsen silinmez.

Kurmadan kullanmak için `lastcopy-app.exe` dosyasını doğrudan çalıştırabilirsin. Yanındaki `WebView2Loader.dll` aynı
klasörde kalmalı.

Kaynaktan derlemek için [Rust](https://rustup.rs) ve Visual Studio C++ Build Tools gerekir:

    cargo build --release -p lastcopy-app

Kurulum dosyası [NSIS](https://nsis.sourceforge.io) ile yapılır, komut `installer/lastcopy.nsi` dosyasının başında.

### Yedekleme kuralları

- Hedefteki hiçbir dosya silinmez, üzerine yazılmaz. Eski sürüm kalır, yenisi `ad (2).uzantı` olur.
- "Her dosyadan 1 adet" tekrarları ve hedef diskte zaten olanları atlar, listelerini `lastcopy-duplicates.csv` dosyasına yazar.
- Kopyalanan her dosya taramadaki içerikle karşılaştırılır, sonra hedef taranıp yeniden kontrol edilir.
- Yedek yarım kalırsa (durdurma, çekilen disk, elektrik kesintisi) program hatırlar. Disk takılınca "Devam et" ile kalan dosyaları kopyalar.
- Kısayollar ve dosya izinleri kopyalanmaz.

### Sağlık kontrolü nasıl çalışır?

Her dosya yeniden okunur. Boyutu ve tarihi aynı kaldığı hâlde içeriği değişen dosya "bozulmuş olabilir" diye
işaretlenir. Bu dosyalar yedeğe kopyalanmaz ve kurallarda kopya sayılmaz. Bazı programlar (örneğin şifreli disk
dosyaları) tarihi bilerek değiştirmez; böyle bir dosyada "değişikliği kabul et" de. İlk okumadan önce oluşan
bozulma anlaşılamaz.

"Sağlamını geri getir" düğmesi, sağlam kopyayı bozuk dosyanın yanına `ad (sağlam).uzantı` olarak koyar. Bozuk dosyaya
dokunmaz.

### Komut satırı

Karşılaştırma ve yedekleme şimdilik yalnızca masaüstü uygulamasında.

    cargo install --path crates/cli

    lastcopy add laptop ~/Belgeler
    lastcopy add usb /media/ben/USB
    lastcopy scan laptop
    lastcopy scan usb --jobs 1     # mekanik diskte 1 daha hızlıdır
    lastcopy status                # genel durum
    lastcopy single                # tek kopyası olan dosyalar
    lastcopy can-wipe usb          # bu diskteki her şey başka yerde var mı?

Tarama bittikten sonra diski çıkarabilirsin; katalog bilgisayarında kalır.

### Bilmen gerekenler

- Karar yalnızca taranan klasörleri kapsar. Bir diski silmeden önce diskin tamamını ekle ve diğer diskleri yeniden tara.
- Aynı diskteki iki kopya tek sayılır. Windows'ta aynı diskin C: ve D: gibi bölümleri tanınır. Linux'ta bölümler, şifreli diskler ve Btrfs alt birimleri de tanınır. macOS'ta ve birden çok diske yayılan Btrfs'te tanınmaz; ikisine de aynı `--disk` adını ver.
- Tarih ve boyutu değişmeyen dosya yeniden okunmaz. Sessiz bozulmayı yakalamak için `scan --full` kullan.
- Okunamayan dosyalar yedeklenmemiş sayılır. OneDrive'da olup indirilmemiş dosyalar da öyle; lastcopy onları indirmez.
- Çöp kutusu, `System Volume Information`, `Thumbs.db`, `desktop.ini`, `.DS_Store` ve Btrfs'teki `.snapshots` alt birimi atlanır.
- Kısayollar (symlink) ve boş dosyalar karşılaştırılmaz.
- Yeniden sıkıştırılmış fotoğraf farklı dosya sayılır.

## English

On Windows, run the setup file; run it again to reinstall or remove lastcopy.
To build the desktop app: `cargo build --release -p lastcopy-app`. Command line:

    cargo install --path crates/cli
    lastcopy add laptop ~/Documents
    lastcopy scan laptop
    lastcopy single
    lastcopy can-wipe laptop

Verdicts cover scanned folders only. Copies on one disk count once. Partitions
of one disk and Btrfs subvolumes are recognised on
Windows and Linux; on macOS and multi-disk Btrfs give them the same `--disk`
name. Unreadable and online-only files count as not backed up. Symlinks and
empty files are not compared; recycle bins and system leftovers are skipped.

The desktop app can also compare a disk with its backup, show every place a file
is in, and back up with folders intact (one of each file, or an exact copy).
Backups never delete or overwrite anything in the target.

Protection rules ("my photos on at least 2 disks, in different places") show what
falls short. The health check reads every file again and flags files whose content
changed although size and date did not, with the location of a healthy copy.

Güvenlik ve gizlilik / Security and privacy: [SECURITY.md](SECURITY.md)

## Yol haritası / Roadmap

1. Telefon ve Google Takeout arşivleri
2. Bulut depolama
3. Yeniden sıkıştırılmış fotoğraflar için benzerlik

## Lisans

MIT
