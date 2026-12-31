# AfterDay Editor

Edytor gier 3D, który działa na **tablecie z Androidem**, na **Windows** i na **Linuksie**. W środku jest cały silnik AfterDay: ten sam program buduje scenę, pisze skrypty w Lua i od razu uruchamia grę.

![Edytor w układzie dla tabletu](docs/tablet.png)

**[Dokumentacja](docs/README.md)** · [Pierwsza gra w 10 minut](docs/pierwsza-gra.md) · [Funkcje Lua](docs/skrypty.md)

## Pobieranie

Gotowe programy są w zakładce **Releases**:

| Plik | Dla kogo |
|---|---|
| `AfterDayEditor.apk` | tablety z Androidem 8 lub nowszym (64-bitowy ARM) |
| `AfterDayEditor-Windows.zip` | Windows 10 i 11: rozpakuj i uruchom `AfterDayEditor.exe` |
| `AfterDayEditor-Linux.tar.gz` | Linux: rozpakuj i uruchom `./AfterDayEditor` |

Na tablecie edytor zapyta o dostęp do plików. Z nim projekty leżą w folderze `AfterDayEditor` w pamięci tabletu, zostają po odinstalowaniu programu i można importować modele, obrazy i dźwięki. Bez niego projekty leżą w folderze samego edytora i znikają razem z nim.

## Obsługa dotykiem

| Gest | Co robi |
|---|---|
| stuknięcie | wybiera obiekt |
| przeciągnięcie jednym palcem | rozgląda kamerą (w menu ☰ można włączyć krążenie wokół wybranego obiektu) |
| przeciągnięcie dwoma palcami | przesuwa kamerę |
| szczypanie | przybliża i oddala |
| gałka w lewym rogu, strzałki w prawym | lot kamerą |
| kolorowe uchwyty obiektu | przesuwanie, obrót i skala, w skokach po włączeniu **Snap** |

- Pasek po lewej wysuwa panele: scenę, pliki, log, szczegóły obiektu i ustawienia świata. Gdy tablet stoi pionowo, pasek jest na dole.
- **+ Add** wstawia obiekty przed kamerę. **▶ Play** uruchamia grę na całym ekranie, z gałką i przyciskami, a **⏹ Stop** wraca do edycji.
- Edytor ma własną klawiaturę ze znakami do programowania, polskimi literami i strzałkami. Chowa się, gdy podłączona jest prawdziwa.
- Skrypty Lua i inne pliki tekstowe otwiera i zapisuje panel **Files**.
- **☰ → GitHub** pobiera grę z repozytorium, aktualizuje ją i wysyła zmiany ([opis](docs/github.md)).
- Wielkość przycisków zmienia **Size** w menu ☰.
- Gdy system zamknie edytor w tle, przy następnym otwarciu projektu można przywrócić niezapisaną scenę.

Więcej: [Edytor](docs/edytor.md).

Na komputerze ten widok włącza się sam przy pierwszym dotknięciu ekranu albo opcją **Touch interface**. Bez niej jest zwykły układ dla myszki i klawiatury: prawy przycisk i `W/A/S/D/Q/E` latają kamerą, `W/E/R` wybiera uchwyty, `F` pokazuje wybrany obiekt, `Ctrl+D` go powiela, `Ctrl+S` zapisuje.

## Budowanie ze źródeł

Potrzebny jest [Rust](https://rustup.rs), a na Linuksie także `libasound2-dev` i `pkg-config`.

```sh
cargo run --release -p ad_editor             # edytor
cargo run --release -p ad_editor -- --touch  # od razu w układzie dla palców
cargo test --workspace --release

python tools/editor.py windows AfterDayEditor-Windows.zip
python tools/editor.py linux AfterDayEditor-Linux.tar.gz
python tools/android/build.py --editor AfterDayEditor.apk
```

Czego potrzebuje każdy z tych skryptów, mówi jego początek. Nowa pozycja na górze [CHANGELOG.md](CHANGELOG.md) sprawia, że GitHub sam buduje wszystkie trzy wersje i dodaje je do Releases.

Android instaluje nową wersję na starą tylko wtedy, gdy obie mają ten sam podpis. Żeby podpis był stały, dodaj w sekretach repozytorium swój klucz: `ANDROID_KEYSTORE_BASE64` i, jeśli hasło nie brzmi `android`, `ANDROID_KEYSTORE_PASSWORD`.
