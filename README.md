# lastcopy

**Bilgisayarın bugün bozulsa hangi dosyaların gider? Öğren ve tek düğmeyle yedekle.**

[![CI](https://github.com/kutsibalci/lastcopy/actions/workflows/ci.yml/badge.svg)](https://github.com/kutsibalci/lastcopy/actions/workflows/ci.yml)
[![Lisans: GPL v3](https://img.shields.io/badge/lisans-GPL--3.0-blue)](LICENSE)

[English](README.en.md)

Örneğin 2.000 fotoğrafın var, 1.700'ünü harici diskine atmışsın. lastcopy kalan 300'ü bulur ve diske kopyalar. Dosyaları
adına değil içeriğine göre tanır. **Var olan dosyalarını silmez, taşımaz, değiştirmez.**

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/dark.png">
  <img src="docs/light.png" alt="Ana sayfa: bilgisayar bozulsa kaybolacak dosyalar, türlerine göre">
</picture>

> [!NOTE]
> Sürüm 0.11, deneme aşamasında. Önce önemsiz dosyalarla dene ve bir diski yalnızca lastcopy'nin sözüne güvenerek silme.

## Nasıl kullanılır

1. **Kontrol et**'e bas. Bilgisayarındaki dosyaların kaçının başka diskte kopyası olmadığını söyler.
2. Harici diskini tak, **Diskime yedekle**'ye bas ve diski seç. Diskte zaten olanlar atlanır, eksikler kopyalanır.

İlk kontrol her dosyayı okur, büyük diskte uzun sürebilir. Durdurup sonra devam edebilirsin.

## Diğer araçlar

| | |
|---|---|
| **Bu bilgisayarı tara** | Klasör seçmeden, tek tıkla bütün bilgisayarı tarar. Windows ve programları atlar. |
| **Tek kopyalar** | Yalnızca bir diskte duran dosyaları büyükten küçüğe listeler. |
| **Silebilir miyim?** | Bir diskte taranan her şeyin başka bir diskte kopyası olup olmadığını söyler. |
| **Aynı dosyalar** | Bir dosyanın kaç yerde ve hangi disklerde durduğunu gösterir. Adı farklı olsa da tanır. |
| **Karşılaştır** | Bir diskin yedeğinde neyin eksik, neyin değişmiş olduğunu bulur. |
| **Yedekle** | Klasör yapısını koruyarak kopyalar: her dosyadan 1 adet veya birebir kopya. |
| **Kaldığı yerden devam** | Disk çekilir veya elektrik kesilirse hatırlar, disk takılınca kalanı kopyalar. |
| **Koruma kuralları** | "Fotoğraflarım en az 2 diskte, farklı yerlerde olsun" dersin, eksikleri gösterir. |
| **Sağlık kontrolü** | Sessizce bozulan dosyaları bulur, sağlam kopyanın yerini gösterir ve yanına geri getirir. |

Ayrıca:

- Derleme çıktısı, önbellek ve geçici dosyaları gizler. İstersen gösterir, "Silebilir miyim?" yine hepsini sayar.
- Taranan diskleri çıkarsan da listede kalır, takılı olmadan sorgulayabilirsin.
- Aynı fiziksel diskin C: ve D: bölümlerini tek disk sayar. USB'nin harfi değişse de onu tanır (Windows).
- OneDrive'da olup bilgisayara inmemiş dosyaları indirmez.
- Türkçe ve İngilizce, açık ve koyu tema.
- Hesap yok, reklam yok, veri toplama yok.

<p>
  <img src="docs/protect.png" width="49%" alt="Koruma ekranı: fotoğraflar için en az 2 disk kuralı ve eksik dosyalar">
  <img src="docs/health.png" width="49%" alt="Sağlık ekranı: bozulmuş olabilecek bir dosya ve sağlam kopyası">
</p>

## Kurulum

[Sürümler](https://github.com/kutsibalci/lastcopy/releases) sayfasından `lastcopy-kurulum.exe` dosyasını indirip çalıştır
(Windows 10 ve 11, 64 bit). Yönetici izni istemez. Zaten kuruluysa aynı dosya "Yeniden kur" ve "Kaldır"
seçeneklerini gösterir. Kaldırırken, ayrıca işaretlemezsen disk listen ve kuralların silinmez.

Kurulum dosyası henüz dijital imzalı değil, Windows "bilinmeyen yayımcı" uyarısı gösterebilir.

<details>
<summary>Kaynaktan derlemek</summary>

[Rust](https://rustup.rs) gerekir. Windows'ta ayrıca Visual Studio C++ Build Tools, Linux'ta
[Tauri'nin istediği paketler](https://tauri.app/start/prerequisites/) gerekir.

    cargo build --release -p lastcopy-app

Kurulum dosyası [NSIS](https://nsis.sourceforge.io) ile yapılır, komut `installer/lastcopy.nsi` dosyasının başındadır.
</details>

## Güven

Yedekleme hedefteki hiçbir dosyanın üzerine yazmaz. Aynı adda farklı bir dosya varsa yenisi `ad (2).uzantı` olur.
Kopyalanan her dosyanın içeriği doğrulanır.

Bu söz her değişiklikte sınanır: [no_harm.rs](crates/core/tests/no_harm.rs) testi bütün özellikleri rastgele klasörlerde
çalıştırır ve eski dosyaların değişmediğini kontrol eder. Ayrıntılar ve bilinen sınırlar: [SECURITY.md](SECURITY.md)

## Bilmen gerekenler

- Sonuçlar yalnızca eklediğin yerler için geçerlidir. Bir diski silmeden önce tamamını ekle ve diğer diskleri yeniden tara.
- "Bu bilgisayarı tara" programların kendi verilerini (AppData, `.` ile başlayan klasörler) atlar. Bunları da görmek için
  klasörü ayrıca ekle.
- Hızlı tarama, tarihi ve boyutu değişmeyen dosyayı yeniden okumaz. Bozulmayı Sağlık kontrolü bulur.
- İlk taramadan önce bozulmuş bir dosya anlaşılamaz.
- Yeniden sıkıştırılmış fotoğraf (örneğin WhatsApp'tan gelen) farklı dosya sayılır.
- Kısayollar, boş dosyalar, çöp kutusu ve `Thumbs.db` gibi sistem dosyaları karşılaştırılmaz.
- macOS'ta aynı diskin farklı bölümleri tanınmaz.

## Komut satırı

    cargo install --path crates/cli

    lastcopy add laptop ~/Belgeler
    lastcopy scan laptop
    lastcopy single
    lastcopy can-wipe laptop

Karşılaştırma, yedekleme ve kurallar şimdilik yalnızca masaüstü uygulamasında.

## Yol haritası

- [ ] Dijital imza
- [ ] Telefon ve Google Takeout arşivleri
- [ ] Yeniden sıkıştırılmış fotoğrafları tanıma
- [ ] Bulut depolama

## Katkı

Hata bildirimi ve fikirler için [konu aç](https://github.com/kutsibalci/lastcopy/issues). Kod gönderirken `cargo fmt`
ve `cargo test` çalıştır. Gönderdiğin katkı projenin lisansıyla yayınlanır.

## Lisans

Copyright © 2026 Hüseyin Kutsi Balcı

[GNU GPL v3](LICENSE) veya sonrası. Kullanabilir, inceleyebilir, değiştirebilir ve paylaşabilirsin. Değiştirilmiş hâlini
dağıtırsan kaynak kodunu aynı lisansla açman ve telif bildirimini koruman gerekir.
