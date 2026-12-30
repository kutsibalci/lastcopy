# Güvenlik ve gizlilik

## Dosyaların

- lastcopy var olan hiçbir dosyanı silmez, taşımaz, değiştirmez.
- Yalnızca iki durumda dosya yazar: sen yedek alırken seçtiğin klasöre, bozuk bir dosyayı geri getirirken onun yanına.
- Aynı adda dosya varsa üzerine yazmaz, yenisini `ad (2).uzantı` olarak ekler. Tek istisna kendi yazdığı
  `lastcopy-duplicates.csv` listesidir.
- Kopya, içeriği doğrulanıp diske tam yazılmadan gerçek adını almaz.
- Bu sözü [no_harm.rs](crates/core/tests/no_harm.rs) testi sınar: rastgele klasörlerde bütün özellikleri çalıştırır ve
  önceki dosyaların içeriğini, tarihini ve salt okunur ayarını karşılaştırır.

## Gizliliğin

- lastcopy'nin kendi kodu internete bağlanmaz. Hesap, reklam, kullanım ölçümü yoktur.
- Kayıtlar (dosya adları, boyutlar, içerik özetleri) yalnızca bilgisayarında durur: `%APPDATA%\lastcopy`.
  Bu kayıt şifreli değildir.
- Pencere, Windows'un parçası olan Microsoft WebView2 ile çizilir. Onun davranışı Microsoft'un ayarlarına bağlıdır.
- Yönetici izni istemez.

## Bilinen sınırlar

- Klasör izinleri, kısayollar (symlink) ve NTFS ek veri akışları yedeklenmez.
- Kopyalama sırasında açık olan ve değişen dosyalar atlanır ve bildirilir.
- "Silebilir miyim?" yalnızca taranan yerler için geçerlidir.

## Açık bildirme

Lütfen herkese açık bir konu açma. GitHub'da "Security" sekmesindeki "Report a vulnerability" düğmesini kullan.

---

# Security and privacy

lastcopy never deletes, moves or changes a file that already exists. It writes only new files: into the folder you
choose for a backup, or next to a damaged file you restore. The only file it replaces is its own list,
`lastcopy-duplicates.csv`. The `no_harm.rs` test checks this on random folders.

Its own code makes no network connections and collects nothing. Records stay in `%APPDATA%\lastcopy`, unencrypted. The
window is drawn by Microsoft WebView2, which follows Microsoft's settings.

Permissions, symlinks and NTFS alternate data streams are not backed up. Please report vulnerabilities privately with
"Report a vulnerability" in the Security tab.
