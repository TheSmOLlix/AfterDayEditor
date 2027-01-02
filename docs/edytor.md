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
| prawy przycisk + `W` `A` `S` `D` `Q` `E` | lot kamerą, z `Shift` szybciej; kursor znika i wraca na środek widoku |
| kółko myszy nad widokiem | prędkość kamery od 1 do 8 (zapamiętywana) |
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

## Okna i wielkość interfejsu (układ dla myszki)

- **Rozmiar paneli:** przeciągnij krawędź panelu. Content browser ma własną górną krawędź, więc można go podnieść.
- **Wyciąganie:** przycisk **🗗** w rogu panelu robi z niego okno, które przesuwasz za tytuł i rozciągasz za krawędzie. **✕** odkłada je na miejsce. Okna zostają wewnątrz okna edytora.
- **Wielkość interfejsu:** przycisk **UI 100%** na pasku albo **Ctrl +**, **Ctrl −**, **Ctrl 0**. Tam też **Put all windows back**.

## Agent AI

Przycisk **AI agent** na pasku (na tablecie w menu **☰**) otwiera czat. Dwie listy nad czatem wybierają **usługę** i **model**. W **Settings** ustawia się usługi; wszystko zapisuje się od razu.

| Pole | Co zrobić |
|---|---|
| **+ Add provider** | Anthropic, OpenAI, OpenRouter, Ollama albo LM Studio; można dodać kilka |
| **Name** | nazwa na liście |
| **Anthropic (Claude)** / **OpenAI-compatible** | rodzaj API |
| **Address of the API** | adres usługi, dla serwerów zgodnych z OpenAI razem z `/v1` |
| **API key** | Twój klucz; lokalny serwer zwykle go nie potrzebuje |
| **Models** | nazwy modeli tej usługi; zaznaczony odpowiada. **sees**: model przyjmuje obrazy |

**Claude Code** zamiast klucza API: **+ Add provider → Claude Code**. Edytor uruchamia program `claude` z tego komputera, na koncie, na którym jest zalogowany (najpierw `claude` i `/login` w terminalu), i zużywa limity tego konta. Drugie konto wskazuje pole **Folder of the account** (to samo, co zmienna `CLAUDE_CONFIG_DIR`). Własne narzędzia Claude Code są wyłączone, działa tylko na narzędziach edytora. To do użytku własnego: w programie rozdawanym innym należy używać kluczy API.

Trzecia lista nad czatem (**effort**) ustawia, jak długo model myśli: `low`, `medium`, `high`, `xhigh`, `max`, a w Claude Code też `ultracode`. Zapisuje się osobno dla każdego modelu. Ponieważ Claude Code nie ma tu własnych narzędzi, `ultracode` nie uruchamia workflow z pomocnikami i działa w praktyce jak `xhigh`. Wyższy poziom to więcej zużytego limitu. Przycisk **⏷** przy nazwie modelu podpowiada wersje Claude.

Przy Claude Code pod listami widać limity konta: **5h** i **Weekly**, z procentem zużycia i czasem odnowienia.

**Antigravity** używa programu `agy` i jego konta Google, bez klucza. W Settings przycisk **Log in** otwiera przeglądarkę do zalogowania. Każdy profil Antigravity ma własny folder (`agy_accounts/profileN` w folderze ustawień), więc konta się nie mieszają i trzeba zalogować każdy osobno; konto `agy` z terminala zostaje bez zmian. Rozdzielanie kont działa na Linuksie. Poziom myślenia jest w nazwie modelu. Nie przyjmuje obrazków, więc agent nie ogląda zrzutów ekranu. Rozmowy zapisują się w historii `agy`. Pod listami widać limity konta.

**Grok** używa programu `grok` i konta xAI, bez klucza. W Settings przycisk **Log in** otwiera przeglądarkę. Każdy profil ma własny folder (`grok_accounts/profileN` w folderze ustawień), więc konta się nie mieszają i trzeba zalogować każdy osobno; logowanie `grok` w terminalu zostaje bez zmian. Pytanie idzie tekstem, więc agent nie ogląda zrzutów ekranu. Pod listami widać limit planu (tydzień albo miesiąc), o ile zainstalowana wersja `grok` podaje go programom; `grok` 1.0.122 potrafi tego nie robić i wtedy jest tam o tym informacja. Poziom myślenia: `none`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`.

**Grok (xAI API)** wymaga klucza API z konsoli xAI.

**Na tablecie z Androidem** agent działa tylko przez klucz API (Anthropic, OpenAI-compatible, w tym xAI). Claude Code, Antigravity i program `grok` wymagają komputera i nie są tam pokazywane. Adres `localhost` (Ollama, LM Studio) oznacza wtedy sam tablet; dla modelu na komputerze wpisz jego adres w sieci.

Listy modeli pobierają się same od każdego providera (przy API po podaniu klucza). Nowe modele dopisują się do listy; **Fetch models** pyta jeszcze raz.

**Sub-agents** (pole pod wyborem modelu) pozwala agentowi oddać części pracy pomocnikom: innym rozmowom z tymi samymi narzędziami sceny i plików, bez klikania w interfejsie. Kilku myśli równolegle (najwyżej 6), a ich zmiany w edytorze idą po kolei. Można im wybrać inny provider lub model. Zużywają limity szybciej.

Zmiana modelu w tej samej usłudze zachowuje rozmowę. Inna usługa (albo model bez **sees** po modelu z obrazami) zaczyna nową.

Agent buduje sceny, dodaje i zmienia obiekty, pisze skrypty Lua i pliki projektu, włącza grę, czyta **Log** i klika przyciski edytora. Nie zmienia kodu samego silnika (Rust).

- **Stop** przerywa pracę, **New chat** zaczyna od nowa.
- Zmiany sceny cofa **Undo**. Poprzednie wersje nadpisanych i usuniętych plików trafiają do `.adcache/agent_backup`.
- Agent może nacisnąć każdy przycisk, także wysyłanie na GitHuba. Treść plików projektu trafia do wybranej usługi AI i może zawierać polecenia dla modelu, więc nie uruchamiaj agenta na cudzym projekcie, któremu nie ufasz.
- Klucz leży w pliku `agent.json` w folderze ustawień edytora, niezaszyfrowany.
- W wersji w przeglądarce agenta nie ma. Osobnego okna Actor Editor agent nie obsługuje, a podczas gry nie steruje postacią.

## Częste kłopoty

| Problem | Co zrobić |
|---|---|
| Nie widać plików tabletu | **Allow access** na ekranie projektów |
| Obiekt przelatuje przez podłogę | oba potrzebują **RigidBodyComponent**: podłoga **Fixed**, obiekt **Dynamic** |
| Skrypt nic nie robi | sprawdź **Log** oraz pola **Script Enabled** i **Script File** |
| Wszystko jest ciemne | dodaj **Sun (DirectionalLight)** albo zwiększ **Exposure (EV)** w **World** |
| Przyciski są za małe | **☰ → Size** |
| Edytor zwalnia | wyłącz w **World** **GTAO** i **HDR Bloom**, zmniejsz liczbę świateł z cieniami |
