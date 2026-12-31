# Silnik AfterDay

Autorski silnik 3D w języku **Rust** (`wgpu`, `winit`, `egui`, `mlua`). O samym edytorze: [README](../README.md).

**Numer silnika** jest szesnastkowy (`0x18`, `0x19`, `0x1A`…) i rośnie o jeden z każdą wysłaną zmianą silnika. Stoi w jednym miejscu, `ENGINE_VERSION` w `crates/ad_core/src/lib.rs`, a widać go w edytorze, w logu i na pasku FPS. Edytor i gry mają własną, zwykłą numerację (`0.2.3`), bo takiej wymagają Android i Releases.

- **Architektura World / Actor / Component (w stylu UE5 zamiast Node/Scene):**
  - `World` zarządza aktorami, spawnem/niszczeniem i ustawieniami środowiska (`WorldEnvironment`).
  - `Actor` posiada `RootComponent` (`Transform`) oraz listę komponentów (`StaticMeshComponent`, `DirectionalLightComponent`, `PointLightComponent`, `SpotLightComponent`, `CameraComponent`, `LuaScriptComponent`).
- **Skryptowanie w Lua 5.4 (`ad_lua`):**
  - Izolowane środowiska na aktora z cyklem życia `BeginPlay(self)`, `Tick(self, dt)`, `EndPlay(self)`.
  - API `self:*`, `World.*`, `Input.is_key_down(...)`, `Engine.log(...)`.
  - Ruch postaci: `World.find_path(x1, y1, z1, x2, y2, z2, promien, wysokosc)` zwraca listę punktów `{x, y, z}` omijającą nieruchome przeszkody albo `nil`.
  - Dźwięki komponentów `AudioSource`: `self:play_sound(nazwa, narastanie_s)`, `self:stop_sound(nazwa, wyciszanie_s)`, `self:set_sound_pitch(nazwa, wysokosc)`.
  - Animacje glTF: `self:play_animation(klip, petla, tempo, przejscie_s)` z płynnym przejściem i `self:set_animation_speed(tempo)`.
  - Gracze: `World.players()` zwraca wszystkich, którzy grają. `gracz:hud(tekst)` pisze tylko na ekranie tego gracza, `Engine.hud(tekst)` u wszystkich.
- **Własne ekrany gry (`ad_lua::screen`):** jeśli obok `afterday.project` leży `menu.lua`, silnik woła jego `Draw(dt)` w każdej klatce.
  - `Screen.rect/circle/shape/text(...)` rysują na polu 1600 x 900, które zawsze mieści się w oknie. `shape` przyjmuje ścieżkę SVG, także obróconą i przyciętą inną ścieżką. Czcionki to pliki z `Content/Fonts`, wybierane nazwą pliku.
  - `Screen.mouse_x`, `mouse_y`, `clicked`, `typed`, `pressed("ENTER")` mówią, co robi gracz. `Screen.music(...)` i `Screen.sound(...)` grają.
  - `Game.state` to `menu`, `joining`, `room` albo `playing`. `Game.play_alone()`, `host(nick)`, `join(kod, nick)`, `start()`, `leave()`, `resume()`, `quit()` sterują grą, a `Game.save/load` pamięta teksty między uruchomieniami.
  - Podczas gry ten sam skrypt rysuje napisy (`Game.hud`) i pauzę (`Game.paused`).
  - Ustawienia grafiki: `Game.fps`, `Game.frame_ms`, `Game.set_quality("low"|"medium"|"high"|"ultra")`, `Game.set_bloom/ssao/taa(true/false)`, `Game.set_exposure(ev)`, `Game.set_vsync(true/false)`, `Game.set_fps_limit(0 albo 30/60/120/144)`. Silnik pamięta je na tym komputerze. W skrypcie poziomu to samo robi `Engine.fps()`, `Engine.frame_ms()`, `Engine.set_quality(...)` i `Engine.graphics()`.
- **Gra wieloosobowa (`ad_net`):** gospodarz symuluje poziom i skrypty, każdy gracz porusza się u siebie bez opóźnienia, a innych widzi płynnie z opóźnieniem 0,1 s.
  - Miejsca graczy to aktorzy gracza w scenie, w ich kolejności. Własne ciało gracza ukrywa `hide_from_owner` na siatce.
  - Pokoje przez internet działają przez Epic Online Services, bez logowania i bez żadnego okna Epic. Klucze są w `online.json` projektu, biblioteka `EOSSDK-Win64-Shipping.dll` obok programu, w projekcie albo w Unreal Engine.
  - Bez kluczy pokoje działają na jednym komputerze, z kodem `LOCAL`.
- **Autorskie shadery WGSL pisane od zera (`assets/shaders/`):**
  - `depth.wgsl` — mapa cieni kierunkowych + depth pre-pass.
  - `sky_atmosphere.wgsl` — proceduralne rozpraszanie Rayleigh + Mie oraz tarcza słoneczna HDR.
  - `pbr.wgsl` — Cook-Torrance GGX, kompensacja wielokrotnego rozpraszania, dyfuzja Burley, dwuwarstwowy `ClearCoat`, `Subsurface`, cienie PCF 3x3, oświetlenie punktowe, reflektory stożkowe z miękkimi cieniami (do 4 map cieni naraz) i wykładnicza mgła wysokościowa (`Height Fog`).
  - `ssao.wgsl` — Screen-Space Ambient Occlusion + filtracja dwustronna.
  - `bloom.wgsl` — dwufazowy HDR Bloom (Karis downsample + tent upsample).
  - `tonemap.wgsl` — operatory ACES Filmic, AgX i Neutral, ekspozycja EV, winieta, aberracja chromatyczna i ziarno.

## Uruchamianie

```powershell
cargo test
cargo run -p ad_editor
```

Nowe klocki dla gier:

- **PaintLayer** - warstwa brudu, śniegu albo farby na podłodze. Skrypt ściera ją i nakłada przez `World.paint(x, z, promień, ile)`, a `World.painted()` mówi, ile jej zostało. Starte miejsce jest przez chwilę mokre.
- **Strands** - frędzle, liny i włosy, które bujają się i leżą na podłodze.
- `Shared.nazwa = wartość` - skrypt gospodarza ustawia, skrypty na wszystkich komputerach czytają.
- `gracz:is_key_down("E")` działa też dla graczy z innych komputerów. `gracz:get_nick()`, `set_frozen`, `look`, `set_fov`, `aktor:set_visible`, `aktor:set_body_mode`.
- **Voice chat:** `Engine.listen()` włącza mikrofon, a silnik przesyła głos do pokoju i odtwarza go z miejsca, w którym stoi gracz (kodek Opus). `gracz:get_voice()` mówi, jak głośno ktoś mówi, a `gracz:set_hearing(głośność, stłumienie, z_miejsca)`, jak go słychać na tym komputerze. Nic nie jest nagrywane. Gracz ma wyłącznik (`Game.set_microphone`) i głośność (`Game.set_voice_volume`). Używa biblioteki `opus-pure` (licencja BSD-3-Clause, trzeba ją wymienić w napisach końcowych gry).
- `aktor:move_bone("Jaw", obrót x, y, z, skala x, y, z, przesunięcie x, y, z)` rusza jedną kością modelu na tle animacji, a `aktor:move_bone("Jaw")` ją puszcza.
- `World.set_view(gracz)` - oglądanie oczami innego gracza. `Engine.restart_level()` - lekcja od nowa u wszystkich. `Engine.show(nazwa, wartość)` - wartości dla `menu.lua`, jako `Game.shown`.
- `Engine.load_level("Scenes/Inna.adworld.json")` przenosi wszystkich graczy na inną mapę projektu, także tych, którzy dołączą później. `Save` idzie razem z nimi, a `Shared` zaczyna puste. `gracz:set_speed(chód, bieg)` zmienia prędkość gracza.
- **Zapisy gry:** `Save.nazwa = wartość` w skrypcie gospodarza zostaje na następny raz (`nil` usuwa), a `Save.nazwa` to czyta. `World.get_paint()` i `World.set_paint(tekst)` zapisują i oddają całą warstwę `PaintLayer`. W `menu.lua`: `Game.saves` (lista: `id`, `name`, `changed`, `values`), `Game.create_save(nazwa)`, `Game.delete_save(id)`, `Game.host(nick, id)` i `Game.current_save`. Bez zapisu (np. w grze solo) `Save` działa do wyjścia z gry. Silnik zapisuje sam, także przy zamykaniu gry, do `%APPDATA%/AfterDayEngine/games/<gra>/`. Ostatnia chwila na zapis w skrypcie to `EndPlay`.

Paczka dla graczy: `python tools/package.py ../MojaGra ../MojaGra_paczka` buduje wersję wydaniową i robi folder oraz ZIP z trzema plikami: `MojaGra.exe`, `MojaGra.pak` (cała zawartość gry, skompresowana i zaszyfrowana) i biblioteką DLL gry online. Obok folderu leżą `CZYTAJ.txt` i `LICENSES.txt`. Program po dwukliku od razu uruchamia grę i czyta ją prosto z `MojaGra.pak`, bez rozpakowywania. Klucz powstaje przy pierwszym pakowaniu w `target/game/key.txt` i jest wbudowany w program: to chroni przed zaglądaniem do plików, ale nie przed kimś, kto umie rozebrać sam program. Jego logi są w `%APPDATA%/AfterDayEngine/last_game.log`.

Wersja dla testerów: `--debug` w `tools/package.py`, `tools/android/build.py` i `tools/web/build.py` (albo `cargo run -p ad_editor --features debug_tools -- ../MojaGra --play`) dodaje statystyki i okrągły przycisk z menu narzędzi, na komputerze także pod `F2`: podglądy sceny, nakładki, swobodną kamerę, zatrzymanie i zwolnienie gry, ustawienia obrazu, pomiary. Bez tej opcji nic z tego nie trafia do programu. Gra dodaje własne narzędzia funkcją `DebugTools()` w `menu.lua`, która zwraca listę `{ section, label, run = function(value) }`. Pozycja jest przyciskiem, z `on` przełącznikiem, z `value`, `from` i `to` suwakiem, a z `text` napisem. `Screen.debug` mówi skryptom, czy to ta wersja, a pliku `debug_menu.lua` nie ma w paczkach dla graczy. Kod: `crates/ad_editor/src/debug_menu.rs` (menu) i `crates/ad_render/src/debug.rs` (podglądy).

Konsola deweloperska: w uruchomionej grze `F1` (albo `` ` ``) pokazuje logi silnika, skryptów (`Engine.log`) i pokoju, a nad nimi `LobbyId`, kod pokoju i graczy. `Esc` ją zamyka. Jest w wersji deweloperskiej (`cargo run`). W wersji dla testerów też jest, a w wersji dla graczy (`--release`) działa tylko po dodaniu `--console`.

Wygląd retro (`PostProcessSettings`, w edytorze **Retro look**): `pixel_rows` rysuje obraz z dużych, równych pikseli, `color_levels` ogranicza liczbę odcieni, `dithering` miesza je wzorem kropek, a `lens_distortion` wypukla obraz. Domyślnie wszystko jest wyłączone.

Sterowanie kamerą myszką: przytrzymaj **prawy przycisk myszy** + `W/A/S/D/Q/E` (`Shift` przyspiesza lot). Kliknij **▶ Play (PIE)**, aby uruchomić skrypty Lua aktorów.

Projekt można otworzyć od razu: `cargo run -p ad_editor -- ../MojaGra`. Z `--play` zamiast edytora działa sama gra na pełnym ekranie, a z `--play --local` w oknie i z pokojami na jednym komputerze, do prób w kilku oknach. Własną ikonę projektu wystarczy położyć jako `icon.png` obok `afterday.project`: pokazuje ją menedżer projektów, a w trybie Play dostaje ją okno gry. Aktor gracza (menu dodawania: **Player (first person)**) w trybie Play przejmuje mysz: `W/A/S/D`, `Shift`, `Esc` uwalnia kursor. Logika gry należy do projektu: skrypty z `script_path`, API `Input.*`, `Engine.hud(...)`.
