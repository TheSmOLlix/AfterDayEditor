# Silnik od środka

Dla osób, które zmieniają kod w Rust. O robieniu gier mówi [reszta dokumentacji](README.md).

Silnik jest napisany w **Rust** i używa `wgpu` (grafika), `winit` (okna), `egui` (edytor), `mlua` (Lua 5.4), Rapier (fizyka) i Kira (dźwięk).

## Budowa

| Skrzynka w `crates/` | Co robi |
|---|---|
| `ad_core` | kolory, położenia, log, czytanie plików także z paczki gry, numer silnika |
| `ad_world` | świat, aktorzy, komponenty, teren, cofanie zmian. Nie wie nic o rysowaniu |
| `ad_assets` | pliki projektu i ich numery w `.meta` |
| `ad_physics` | fizyka, chodzenie gracza, promienie, szukanie drogi |
| `ad_audio` | dźwięki i muzyka |
| `ad_lua` | skrypty sceny (`lib.rs`), ekrany gry (`screen.rs`), internet (`net.rs`) |
| `ad_net` | pokoje i przesyłanie graczy |
| `ad_render` | rysowanie |
| `ad_github` | projekt w repozytorium: logowanie, pobieranie, aktualizacje, wysyłanie |
| `ad_editor` | okno, edytor, układ dla tabletu i uruchamianie gier |

Shadery są w `assets/shaders/` i wchodzą do programu:

| Plik | Co rysuje |
|---|---|
| `depth.wgsl` | mapy cieni i głębia |
| `sky_atmosphere.wgsl` | niebo i słońce |
| `pbr.wgsl` | materiały, światła, cienie, mgła |
| `ocean.wgsl`, `snow.wgsl`, `line.wgsl` | woda, śnieg, linie |
| `ibl_prefilter.wgsl` | odbicia otoczenia |
| `ssao.wgsl`, `bloom.wgsl`, `taa.wgsl`, `tonemap.wgsl` | cienie w zakamarkach, poświata, wygładzanie, końcowe kolory |

Telefony i przeglądarki dostają lżejszy sposób rysowania. Na komputerze włącza go `--mobile-renderer`.

Skrypt sceny albo ekranu, który nie wraca (pętla, także schowana w `pcall` albo w korutynie), jest zatrzymywany po kilku milionach instrukcji Lua. Scena woła go znowu dopiero po zmianie pliku albo tekstu. Ekran zostawia na wierzchu powód i nie woła `Draw`, dopóki plik się nie zmieni. Kod maszynowy z `tools/aot` tego licznika nie przechodzi (`crates/ad_lua/src/fuel.rs`).

## Uruchamianie

```sh
cargo run --release -p ad_editor                         # edytor
cargo run --release -p ad_editor -- ../MojaGra           # od razu z projektem
cargo run --release -p ad_editor -- ../MojaGra --play    # sama gra, bez edytora
cargo test --workspace --release
```

| Opcja | Co robi |
|---|---|
| `--touch` | układ dla palców |
| `--play` | uruchamia grę zamiast edytora |
| `--local` | z `--play`: w oknie i z pokojami na jednym komputerze, do prób w kilku oknach |
| `--console` | konsola pod `F1` także w wersji wydaniowej |
| `--mobile-renderer` | rysuje tak jak telefon |

Testy rysują obrazy, więc potrzebują Vulkan. Bez karty graficznej wystarczy sterownik Mesa (`mesa-vulkan-drivers`).

## Konsola

W uruchomionej grze `F1` albo `` ` `` pokazuje log silnika i skryptów oraz dane pokoju. `Esc` ją zamyka. Jest w wersji deweloperskiej i dla testerów. Log gry wydanej na Windows jest w `%APPDATA%/AfterDayEngine/last_game.log`.

## Wersja dla testerów

Opcja `debug_tools` (w skryptach pakujących `--debug`) dodaje statystyki i okrągły przycisk z narzędziami, na komputerze także pod `F2`. Kod: `crates/ad_editor/src/debug_menu.rs` i `crates/ad_render/src/debug.rs`.

Gra dodaje własne narzędzia funkcją `DebugTools()` w `menu.lua`. Zwraca ona listę `{ section, label, run }`: sama jest przyciskiem, z `on` przełącznikiem, z `value`, `from` i `to` suwakiem, a z `text` napisem.

```lua
local niesmiertelny = false

function DebugTools()
    return {
        { section = "Gracz", label = "Nieśmiertelny", on = niesmiertelny,
          run = function(tak) niesmiertelny = tak end },
        { section = "Gracz", label = "Dodaj 100 monet",
          run = function() Game.send("monety", 100) end },
    }
end

function Draw(dt)
end
```

Pliku `debug_menu.lua` nie ma w paczkach dla graczy, więc takie narzędzia mogą leżeć w nim.

## Nowa funkcja Lua

1. Dodaj ją w `crates/ad_lua/src/lib.rs` (skrypty sceny), `screen.rs` (ekrany) albo `net.rs`.
2. Opisz ją w `docs/skrypty.md` lub `docs/ekrany.md`. Bez tego test `crates/ad_lua/tests/docs.rs` nie przejdzie.

## Narzędzia

| Skrypt | Do czego |
|---|---|
| `tools/editor.py`, `tools/package.py`, `tools/android/build.py`, `tools/web/build.py` | gotowe programy: [Wydawanie gry](wydawanie.md) |
| `tools/aot/generate.py` | tłumaczy Lua na kod maszynowy przed budowaniem, żeby skrypty liczyły szybciej |
| `tools/hotswap.py` | podmienia kod Rust w działającej grze, bez uruchamiania od nowa |
| `tools/gd2lua/gd2lua.py` | tłumaczy GDScript z Godot na Lua |

Jak ich używać i czego potrzebują, mówi początek każdego pliku.

## Numery wersji

Numer silnika jest szesnastkowy (`0x1C`, `0x1D`…) i rośnie o jeden z każdą wysłaną zmianą silnika. To `ENGINE_VERSION` w `crates/ad_core/src/lib.rs`. Edytor i gry mają zwykłe numery (`0.1.0`), bo takich wymagają Android i Releases.

Nowe wydanie edytora: dopisz pozycję na górze `CHANGELOG.md` i wyślij na `main`. GitHub zbuduje wszystkie trzy wersje i doda je do Releases.
