# Edytor

## Projekty

Pierwszy ekran pokazuje Twoje projekty i tworzy nowe:

| Szablon | Co jest w środku |
|---|---|
| **Ready to play** | podłoga, słońce, klocki i gracz: od razu można grać |
| **Materials and lights** | pokaz materiałów i świateł |
| **Empty** | nic |

Projekty leżą w folderze `AfterDayEditor`: na tablecie w jego pamięci (po naciśnięciu **Allow access**), na komputerze w folderze użytkownika. **Open from a folder...** otwiera projekt z dowolnego innego miejsca, a **From GitHub...** [pobiera go z repozytorium](github.md). Do projektów wraca się przez **☰ → Projects**.

## Układ dla palców

Na tablecie jest zawsze. Na komputerze włącza go pierwsze dotknięcie ekranu, pole **Touch interface** albo start z opcją `--touch`.

| Gest | Co robi |
|---|---|
| stuknięcie | wybiera obiekt |
| jeden palec | rozgląda kamerą |
| dwa palce | przesuwają kamerę |
| szczypanie | przybliża i oddala |
| gałka po lewej, strzałki po prawej | lot kamerą, w górę i w dół |

**Pasek na górze:** ☰ menu, cofnij, ponów, **+ Add** (nowy obiekt), **Move / Rotate / Scale**, **Snap**, **Save**, **▶ Play**.

**Pasek z panelami** (z lewej, a w pionie na dole):

| Panel | Co w nim jest |
|---|---|
| **Scene** | lista obiektów. Wybrany ma przyciski **Duplicate**, **Find**, **Edit alone**, **Delete** i **Save as template** (zapisuje go w `Content`, żeby skrypty mogły robić kopie przez [`World.spawn`](skrypty.md#tworzenie-obiektów)) |
| **Files** | pliki projektu |
| **Log** | błędy i to, co wypisują skrypty |
| **Details** | ustawienia wybranego obiektu ([opis](komponenty.md)) |
| **World** | niebo, mgła i obraz ([opis](komponenty.md#świat)) |

**W menu ☰:** **Size** (wielkość przycisków), **Keyboard on the screen** (klawiatura edytora), **Turn around the selected thing** (kamera krąży wokół wybranego obiektu), **Show colliders** (kształty dla fizyki), **Show statistics**, **Load the saved scene again** i **Reload Lua**.

## Układ dla myszki

| Klawisz | Co robi |
|---|---|
| prawy przycisk + `W` `A` `S` `D` `Q` `E` | lot kamerą, z `Shift` szybciej |
| lewy przycisk | wybiera obiekt i ciągnie uchwyty |
| `W` / `E` / `R` | przesuwanie / obracanie / skala |
| `F` | pokazuje wybrany obiekt |
| `Ctrl`+`D` | powiela |
| `Delete` | usuwa |
| `Ctrl`+`Z`, `Ctrl`+`Y` | cofa, ponawia |
| `Ctrl`+`S` | zapisuje scenę |
| `Esc` podczas gry | uwalnia myszkę |

Tu lista obiektów nazywa się **World Outliner**, a ustawienia świata **World & Shaders**.

## Ustawianie obiektów

Wybrany obiekt ma trzy kolorowe uchwyty: czerwony X, zielony Y (w górę), niebieski Z. Środkowy przesuwa swobodnie, a przy skali zmienia wszystkie strony naraz.

**Snap** ustawia w skokach: co 0,25 m, co 15° i co 0,1 skali. Dokładne liczby wpisuje się w **Details**.

**Edit alone** pokazuje sam jeden obiekt, bez reszty sceny.

## Gra w edytorze

**▶ Play** uruchamia scenę. Na tablecie gra zajmuje cały ekran i ma gałkę oraz przyciski **JUMP**, **E**, **F** i **MENU**. **⏹ Stop** kończy, a scena wraca do stanu sprzed gry.

Jeśli projekt ma [`menu.lua`](ekrany.md), **▶ Play** zaczyna od menu gry. Samą scenę uruchamia wtedy **☰ → Play only this level**.

Obraz pochodzi z kamery gracza. Gdy gracza nie ma, zaznacz **Use CameraActor in Play**, żeby patrzeć kamerą ze sceny.

## Pliki

W panelu **Files** pierwsze dotknięcie wybiera plik i pokazuje jego przyciski, a podwójne go otwiera.

**+ Add** tworzy skrypt, scenę, materiał, zapisany obiekt, teren albo folder. Najpierw wpisz nazwę w polu **Name**: litery bez polskich znaków, cyfry, `-` i `_`, bo inne znaki zamieniają się w `_`.

**Import...** kopiuje pliki do otwartego folderu projektu:

| Rodzaj | Końcówki |
|---|---|
| modele 3D | `.glb`, `.gltf` (z plikami `.bin` i teksturami obok) |
| obrazy | `.png`, `.jpg`, `.tga`, `.bmp`, `.hdr`, `.exr` |
| dźwięki | `.ogg`, `.wav`, `.mp3`, `.flac` |
| skrypty i shadery | `.lua`, `.wgsl` |

Najwygodniejszy jest **`.glb`**, bo wszystko jest w jednym pliku. Pliki `.obj` i `.fbx` pojawiają się na liście, ale silnik ich **nie wyświetla**: zapisz je najpierw jako `.glb`, na przykład w Blenderze.

Skrypty i inne pliki tekstowe (`.lua`, `.json`, `.txt`, `.md`, `.csv`, `.toml`, `.ini`, `.wgsl`) otwierają się we wbudowanym edytorze tekstu. W skryptach po wpisaniu np. `World.` albo `self:` pokazuje on przy kursorze pasujące funkcje. Dotknij jednej, żeby ją wstawić.

## Teren

1. **+ Add → Landscape** wstawia teren.
2. W **Details**, przy komponencie terenu, zaznacz **Landscape Edit Mode**.
3. Wybierz pędzel i maluj palcem albo lewym przyciskiem myszki. Kamerę przesuwają wtedy dwa palce.

| Pędzel | Co robi |
|---|---|
| **Sculpt** | podnosi. **Lower** (na komputerze `Shift`) obniża |
| **Smooth** | wygładza |
| **Flatten** | wyrównuje |
| **Noise** | dodaje nierówności |
| **Paint** | maluje warstwę podłoża |

**Radius** to wielkość pędzla, **Strength** siła. Cały teren naraz tworzy **Procedural Generation**. Koniec: **✔ Done**.

## Materiały

- Szybko: w **Details**, przy siatce, wybierz gotowy materiał z **Apply Preset** i zmień suwaki.
- Do wielu obiektów: **Files → + Add → New Material**, otwórz go przez **Edit Graph**, zapisz i użyj **Apply to Actor**.

## Zapisywanie

**Save** zapisuje scenę. Niezapisane zmiany edytor odkłada też sam, gdy system go zamyka albo gdy otwierasz inny projekt. Przy następnym otwarciu zapyta: **Bring back unsaved work?**

## Z czego składa się projekt

```
MojaGra/
  afterday.project         nazwa gry (zwykły tekst)
  icon.png                 ikona gry, własna
  menu.lua                 własne ekrany gry, jeśli chcesz
  Scenes/
    Untitled.adworld.json  scena
  Content/                 modele, obrazy, dźwięki, skrypty
    Fonts/                 czcionki .ttf i .otf do menu
```

Obok plików powstają `.meta`. **Nie usuwaj ich i przenoś razem z plikami**, bo po nich scena rozpoznaje swoje modele. Projekt to zwykły folder: można go skopiować na inne urządzenie albo [trzymać na GitHubie](github.md).

## Częste kłopoty

| Problem | Co zrobić |
|---|---|
| Nie widać plików tabletu | **Allow access** na ekranie projektów |
| Obiekt przelatuje przez podłogę | oba potrzebują **RigidBodyComponent**: podłoga **Fixed**, obiekt **Dynamic** |
| Skrypt nic nie robi | sprawdź **Log** oraz pola **Script Enabled** i **Script File** |
| Wszystko jest ciemne | dodaj **Sun (DirectionalLight)** albo zwiększ **Exposure (EV)** w **World** |
| Przyciski są za małe | **☰ → Size** |
| Edytor zwalnia | wyłącz w **World** **GTAO** i **HDR Bloom**, zmniejsz liczbę świateł z cieniami |
