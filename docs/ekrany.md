# Menu i napisy: `menu.lua`

Jeśli w głównym folderze projektu, obok `afterday.project`, leży plik `menu.lua`, gra zaczyna się od niego. Silnik woła jego funkcję `Draw(dt)` w każdej klatce: w menu, w pokoju i podczas gry.

Panel **Files** pokazuje tylko folder `Content`, więc sam plik `menu.lua` trzeba utworzyć w menedżerze plików. Najprościej: niech `menu.lua` tylko wczytuje skrypt z `Content`, a ten zmieniasz już w edytorze.

```lua
local ekran = Screen.exists("Content/ekran.lua") and Screen.require("Content/ekran.lua")

function Draw(dt)
    if ekran then ekran.draw(dt) end
end
```

## Przykład

Menu z dwoma przyciskami, a w grze napisy i pauza:

```lua
local function przycisk(napis, x, y)
    local w, h = 360, 80
    local nad = Screen.mouse_x > x and Screen.mouse_x < x + w
        and Screen.mouse_y > y and Screen.mouse_y < y + h
    if nad then Screen.hand() end
    Screen.round_rect(x, y, w, h, 16, nad and "#3B82F6" or "#1F2937")
    Screen.text(napis, x + w / 2, y + 52, 34, "#FFFFFF", { align = "center" })
    return nad and Screen.clicked
end

function Draw(dt)
    if Game.state == "menu" then
        Screen.rect(Screen.left, Screen.top, Screen.right - Screen.left, Screen.bottom - Screen.top, "#0B1020")
        Screen.text("MOJA GRA", 800, 300, 110, "#FFFFFF", { align = "center" })
        if przycisk("Graj", 620, 420) then Game.play_alone() end
        if przycisk("Wyjdź", 620, 520) then Game.quit() end

    elseif Game.state == "playing" then
        for i, linia in ipairs(Game.hud) do
            Screen.text(linia, Screen.left + 30, 50 + i * 34, 28, "#FFFFFF")
        end
        if Game.paused then
            Screen.rect(Screen.left, Screen.top, Screen.right - Screen.left, Screen.bottom - Screen.top, "#000000A0")
            if przycisk("Wróć do gry", 620, 380) then Game.resume() end
            if przycisk("Menu", 620, 480) then Game.leave() end
        else
            Screen.touch_controls()
        end
    end
end
```

Dwa miejsca, o których łatwo zapomnieć: z `menu.lua` to ono rysuje `Game.hud`, a na tablecie gałka i przyciski pojawiają się tylko wtedy, gdy woła `Screen.touch_controls()`.

## Ekran

Rysuje się na polu **1600 × 900**, które zawsze mieści się w oknie. Szersze okno ma więcej miejsca po bokach: jego brzegi to `Screen.left`, `Screen.right`, `Screen.top` i `Screen.bottom`. `x` rośnie w prawo, `y` w dół. Wymiary pola to `Screen.width` i `Screen.height`.

Kolor to `"#RRGGBB"` albo `"#RRGGBBAA"`, gdzie `AA` to krycie.

### Rysowanie

| Funkcja | Co rysuje |
|---|---|
| `Screen.rect(x, y, szerokość, wysokość, kolor)` | prostokąt |
| `Screen.round_rect(x, y, szerokość, wysokość, promień, kolor)` | prostokąt z zaokrąglonymi rogami |
| `Screen.circle(x, y, promień, kolor)` | koło |
| `Screen.line(x0, y0, x1, y1, grubość, kolor)` | linię |
| `Screen.polygon(punkty, kolor)` | wielokąt: `{ {x, y}, ... }` albo `{ x, y, x, y, ... }` |
| `Screen.image(plik, x, y, szerokość, wysokość, opcje)` | obraz. Opcje: `color`, `angle`, `round`, `part = { lewo, góra, prawo, dół }` od 0 do 1 |
| `Screen.shape(ścieżka, x, y, skala, kolor, opcje)` | kształt ze ścieżki SVG. Opcje: `scale_y`, `stroke`, `angle`, `pivot_x`, `pivot_y`, `clip` |
| `Screen.text(tekst, x, y, rozmiar, kolor, opcje)` | tekst. `y` to jego dolna linia. Opcje: `font`, `align` (`left`, `center`, `right`), `spacing`, `angle`, `shadow_x`, `shadow_y`, `shadow_color` |
| `Screen.letters(tekst, x, y, rozmiar, kolor, font, kąt)` | to samo szybciej, bez tabeli opcji |
| `Screen.clip(x, y, szerokość, wysokość)`, `Screen.clip_end()` | dalsze rysowanie tylko w tym prostokącie |

`font` to nazwa pliku z `Content/Fonts` bez końcówki.

| Funkcja | Co zwraca |
|---|---|
| `Screen.text_width(tekst, rozmiar, font)` | szerokość tekstu |
| `Screen.image_size(plik)` | szerokość i wysokość obrazu albo `nil` |

Rzeczy, które się nie zmieniają, można narysować raz: `Screen.mark()` przed nimi, `Screen.keep(znak)` po nich, a potem w każdej klatce `Screen.again(zachowane)`.

### Myszka, palec i klawisze

| Nazwa | Znaczenie |
|---|---|
| `Screen.mouse_x`, `Screen.mouse_y` | gdzie jest kursor albo palec |
| `Screen.clicked`, `Screen.mouse_down` | wciśnięto w tej klatce, jest wciśnięty |
| `Screen.right_clicked`, `Screen.mouse_right` | to samo dla prawego przycisku |
| `Screen.scroll_y` | kółko myszki |
| `Screen.pressed("ENTER")` | czy klawisz wciśnięto w tej klatce |
| `Screen.keys`, `Screen.held` | listy: wciśnięte w tej klatce i trzymane |
| `Screen.typed` | tekst wpisany w tej klatce |
| `Screen.is_touch()` | czy steruje palec |
| `Screen.hand()`, `Screen.hide_cursor()` | kursor-rączka, bez kursora |
| `Screen.grab_mouse()` | chwyta myszkę. `Screen.motion_x` i `Screen.motion_y` mówią, o ile się przesunęła |
| `Screen.touch_controls()` | gałka i przyciski silnika |
| `Screen.touch_controls(przyciski, gałka)` | własne: przyciski `{ klawisz, x, y, promień }`, gałka `{ lewo, góra, prawo, dół, promień }`. Rysujesz je sam |
| `Screen.stick` | `{ x, y, środek_x, środek_y }` własnej gałki albo `nil` |

Klawisze mają nazwy takie jak `ENTER`, `ESCAPE`, `SPACE`, `BACKSPACE`, `UP`, `DOWN`, `LEFT`, `RIGHT`, `SHIFT`, `A`.

### Dźwięk

| Funkcja | Co robi |
|---|---|
| `Screen.sound(plik, głośność = 1, wysokość = 1)` | odtwarza raz |
| `Screen.music(plik, głośność = 1)` | muzyka. Gra, dopóki wołasz ją w każdej klatce |
| `Screen.loop(plik, głośność = 1, wysokość = 1)` | dźwięk w kółko, też wołany w każdej klatce |

### Pliki i świat

| Nazwa | Znaczenie |
|---|---|
| `Screen.require(plik, ...)` | uruchamia inny skrypt i zwraca to, co on zwróci |
| `Screen.read_json(plik)` | wczytuje JSON jako tabelę albo `nil` |
| `Screen.exists(plik)` | czy plik istnieje |
| `Screen.time` | sekundy od uruchomienia |
| `Screen.wave(x, z)` | wysokość fali w tym miejscu |
| `Screen.ray(x, y, z, x2, y2, z2, tylko_teren = false)` | gdzie linia między miejscami trafia w coś nieruchomego: `x, y, z` i kierunek powierzchni albo nic |
| `Screen.debug` | czy to wersja dla testerów |

Ścieżki liczą się od folderu projektu, np. `"Content/Audio/klik.ogg"`.

## Game

### Stan

| Nazwa | Znaczenie |
|---|---|
| `Game.state` | `"menu"`, `"joining"` (łączy się), `"room"` (pokój) albo `"playing"` |
| `Game.paused` | czy gracz otworzył pauzę (`Esc`, na tablecie **MENU**) |
| `Game.hud` | lista napisów z `Engine.hud` i `gracz:hud` |
| `Game.shown` | wartości z `Engine.show` |
| `Game.fps`, `Game.frame_ms` | klatki na sekundę, czas klatki |

### Sterowanie grą

| Funkcja | Co robi |
|---|---|
| `Game.play_alone(id_zapisu)` | zaczyna grę solo. Zapis można pominąć |
| `Game.pause()`, `Game.resume()` | pauza i powrót |
| `Game.leave()` | wraca do menu |
| `Game.quit()` | zamyka program |
| `Game.send(nazwa, wartość)` | wysyła wiadomość do skryptów sceny. Odbiera ją `Engine.pop_events()` |
| `Game.copy(tekst)` | kopiuje do schowka |

`Game.host`, `Game.join` i `Game.start` opisuje [Gra wieloosobowa](wieloosobowa.md).

### Zapisy

| Nazwa | Znaczenie |
|---|---|
| `Game.saves` | lista zapisów, ostatnio grany pierwszy: `id`, `name`, `changed`, `values` (wartości `Save`) |
| `Game.current_save` | ten, w który się gra, albo `nil` |
| `Game.create_save(nazwa)` | tworzy zapis i zwraca jego `id` |
| `Game.delete_save(id)` | usuwa |
| `Game.save(nazwa, tekst)`, `Game.load(nazwa)` | pamięta tekst na tym urządzeniu, np. imię gracza |

„Kontynuuj" albo nowa gra, jednym przyciskiem:

```lua
function Draw(dt)
    if Game.state == "menu" and Screen.clicked then
        local ostatni = Game.saves[1]
        Game.play_alone(ostatni and ostatni.id or Game.create_save("Moja gra"))
    end
end
```

### Ustawienia

Silnik pamięta je sam. Aktualna wartość jest w polu, zmienia ją funkcja:

| Pole | Funkcja | Wartości |
|---|---|---|
| `Game.volume` | `Game.set_volume(v)` | od 0 do 1 |
| | `Game.set_music_volume(v)`, `Game.set_sfx_volume(v)` | od 0 do 1: muzyka, efekty |
| `Game.quality` | `Game.set_quality(q)` | `"low"`, `"medium"`, `"high"`, `"ultra"` |
| `Game.bloom`, `Game.ssao`, `Game.taa` | `Game.set_bloom(b)`, `Game.set_ssao(b)`, `Game.set_taa(b)` | `true`, `false` |
| | `Game.set_smooth_edges(b)` | wygładzanie krawędzi |
| | `Game.set_exposure(ev)` | jasność obrazu |
| `Game.fps_limit` | `Game.set_fps_limit(n)` | `0` bez ograniczenia |
| `Game.vsync` | `Game.set_vsync(b)` | `true`, `false` |
| `Game.fullscreen` | `Game.set_fullscreen(b)` | `true`, `false` |
| `Game.mouse_speed` | `Game.set_mouse_speed(v)` | 1 jest jak w scenie |
| `Game.microphone`, `Game.voice_volume` | `Game.set_microphone(b)`, `Game.set_voice_volume(v)` | rozmowa głosowa |

## Inne funkcje, które silnik woła

| Funkcja w `menu.lua` | Kiedy |
|---|---|
| `Closing()` | tuż przed zamknięciem gry |
| `Hiding()` | gdy gracz przechodzi do innej aplikacji. System może wtedy zamknąć grę, więc zapisz, co ważne |
| `DebugTools()` | w wersji dla testerów: zwraca listę własnych narzędzi ([opis](SILNIK.md#wersja-dla-testerów)) |

W `menu.lua` działa też [`Net`](skrypty.md#net), ale nie ma `World`, `Engine` ani aktorów. Ze sceną rozmawia przez `Game.shown` i `Game.send`:

```lua
function Tick(self, dt)          -- skrypt na scenie
    Engine.show("zdrowie", 80)
    for _, wiadomosc in ipairs(Engine.pop_events()) do
        if wiadomosc.name == "ulecz" then Engine.log("Leczenie o " .. wiadomosc.value) end
    end
end
```

```lua
function Draw(dt)                -- menu.lua
    if Game.state ~= "playing" then return end
    local zdrowie = Game.shown.zdrowie or 0
    Screen.round_rect(40, 830, 300, 28, 14, "#00000080")
    Screen.round_rect(40, 830, 3 * zdrowie, 28, 14, "#EF4444")
    if Screen.pressed("H") then Game.send("ulecz", 20) end
end
```
