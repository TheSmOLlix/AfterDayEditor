# Wydawanie gry

Z projektu powstaje osobny program, który od razu uruchamia grę, bez edytora.

**Do tego potrzebny jest komputer** i kod tego repozytorium. Sam edytor na tablecie nie robi jeszcze gotowych gier: skopiuj folder projektu na komputer.

## Przycisk Build w edytorze

**Build** na górnym pasku otwiera okno z ustawieniami:

- **Platforms:** można zaznaczyć kilka naraz, budują się po kolei.
- **Game:** nazwa, wersja (`1.0.0`) i ikona (kwadratowy obrazek staje się `icon.png` projektu).
- **Program:** wersja dla testerów oraz optymalizacja: zwykła, szybsza gra albo mniejszy program (dwie ostatnie budują się dużo dłużej).
- **Output:** folder wyjściowy (każda platforma ma w nim swój), ZIP, uruchomienie gry po buildzie (Linux).
- **Web** i **Android signing:** serwer, zablokowanie zawartości, własny keystore. Hasło nie jest zapisywane.
- Na dole widać, ile miejsca zajmują pozostałości po buildach; **Delete** je usuwa, klucze i gotowe gry zostają.

Ustawienia zapisują się w `.build.json` w projekcie. Edytor przed buildem zapisuje scenę. Jeśli czegoś brakuje na komputerze, okno to wypisze.

## Przygotowanie

1. Zainstaluj [Rust](https://rustup.rs) i Python z biblioteką Pillow: `pip install pillow`.
2. Pobierz repozytorium i jego biblioteki:

```sh
git clone https://github.com/TheSmOLlix/AfterDayEditor
cd AfterDayEditor
cargo fetch
```

3. Połóż w projekcie kwadratową ikonę `icon.png`. Android i strona jej **wymagają**.

W przykładach projekt leży obok repozytorium, w `../MojaGra`.

## Windows

```sh
python tools/package.py ../MojaGra ../MojaGra_paczka
```

Powstaje folder i ZIP: `MojaGra.exe`, `MojaGra.pak` z całą zawartością gry oraz teksty licencji. Gracz rozpakowuje ZIP i uruchamia program. Program dostaje nazwę od folderu projektu.

Na Linuksie potrzebne są jeszcze `g++-mingw-w64-x86-64` i `rustup target add x86_64-pc-windows-gnu`.

Przy pierwszym pakowaniu powstaje klucz w `target/game/key.txt`. Nie publikuj go. Szyfrowanie utrudnia wyjęcie plików z gry, ale nie zatrzyma kogoś, kto umie rozebrać program.

## Linux

Na Linuksie:

```sh
python tools/package.py ../MojaGra ../MojaGra_linux --linux
```

## Android

```sh
GAME_VERSION=1.0.0 python tools/android/build.py ../MojaGra MojaGra.apk
```

W PowerShell wersję ustawia się osobno: `$env:GAME_VERSION="1.0.0"`.

Potrzebne: Android SDK (`ANDROID_HOME`) z `platforms;android-35`, `build-tools;35.0.0` i NDK, Java (JDK) oraz `rustup target add aarch64-linux-android`. APK działa na 64-bitowych urządzeniach z Androidem 8 lub nowszym.

**Podpis:** Android instaluje nową wersję na starą tylko z tym samym podpisem i z numerem nie niższym od poprzedniego. Klucz testowy powstaje sam w `target/android`: zachowaj jego kopię. Własny podaje się w `ANDROID_KEYSTORE` i `ANDROID_KEYSTORE_PASSWORD`.

## Strona internetowa

```sh
python tools/web/build.py ../MojaGra ../MojaGra_strona
```

Powstaje folder, który można wrzucić na dowolny serwer, na przykład na GitHub Pages. Gra używa WebGPU: działa w nowych przeglądarkach, a na iPadzie i iPhonie od systemu 26. Strona musi być pod adresem `https://`, inaczej przeglądarka nie włączy grafiki. Na własnym komputerze wystarczy `http://localhost`.

Potrzebne biblioteki wymienia początek pliku `tools/web/build.py`.

## Wersja dla testerów

Opcja `--debug` w każdym z tych poleceń dodaje statystyki i okrągły przycisk z narzędziami: podglądy sceny, kształty dla fizyki, swobodna kamera, zwalnianie czasu, pomiary. Graczom daj wersję bez niej.

## Zanim wydasz

- [ ] Gra uruchamia się i da się z niej wyjść.
- [ ] Na tablecie widać gałkę i przyciski (`Screen.touch_controls()` w `menu.lua`).
- [ ] W skryptach nie ma haseł ani kluczy.
- [ ] Masz prawo do wszystkich modeli, czcionek i dźwięków. Teksty ich licencji połóż jako `.txt` w `Content`, wtedy trafią do `LICENSES.txt` paczki na Windows.
- [ ] Wersja jest wyższa niż poprzednia.
