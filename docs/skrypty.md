# Skrypty Lua

Skrypt należy do aktora. Silnik sam woła jego funkcje, a każdą można pominąć.

```lua
function BeginPlay(self)   -- raz, na początku gry
    Engine.log("Startuje " .. self:get_name())
end

function Tick(self, dt)    -- przy każdym kroku gry; dt to sekundy od poprzedniego
    self:rotate_euler_deg(0, 90 * dt, 0)
end

function EndPlay(self)     -- na końcu gry albo gdy aktor znika
end
```

Są też [zdarzenia](#zdarzenia): silnik mówi skryptowi, że ktoś wszedł w strefę albo użył aktora.

- `self` to aktor, do którego należy skrypt. Jego funkcje woła się z dwukropkiem: `self:get_position()`.
- Mnóż ruch przez `dt`, wtedy jest tak samo szybki na każdym urządzeniu.
- To Lua 5.4. Działają `math`, `string`, `table`, `utf8` i `coroutine`. Nie ma `io`, `os` ani `debug`, żeby gra nie sięgała do plików gracza.
- Każdy skrypt ma własne zmienne. Wspólne wartości trzymaj w [`Shared`](wieloosobowa.md#shared) albo [`Save`](#zapis-gry).
- Po błędzie skrypt stoi, a przyczyna jest w panelu **Log**.

W opisach `= 1` znaczy: tę wartość można pominąć, a wtedy silnik przyjmie `1`.

**Spis:** [przykłady](#przykłady) · [zdarzenia](#zdarzenia) · [aktor](#aktor) · [gracz](#gracz) · [World](#world) · [Input](#input) · [Engine](#engine) · [zapis gry](#zapis-gry) · [Net](#net)

## Przykłady

**Drzwi**, które otwiera klawisz `E` (na tablecie przycisk **E**). Drzwi potrzebują **RigidBodyComponent** w trybie **Kinematic**, żeby gracz mógł na nie patrzeć:

```lua
local otwarte = false

function OnUse(self, gracz)
    otwarte = not otwarte
    self:turn_to(0, otwarte and 90 or 0, 0, 0.6)
    self:play_sound()
end
```

**Trampolina.** Aktor ma **RigidBodyComponent** z zaznaczonym **Trigger**:

```lua
function OnEnter(self, kto)
    local x, y, z = kto:get_position()
    kto:move_to(x, y + 5, z, 0.5, "out")
end
```

**Platforma**, która jeździ tam i z powrotem:

```lua
local x, y, z

local function jedz(self, w_prawo)
    self:move_to(x + (w_prawo and 6 or 0), y, z, 3, "smooth", function()
        jedz(self, not w_prawo)
    end)
end

function BeginPlay(self)
    x, y, z = self:get_position()
    jedz(self, true)
end
```

**Bomba**: po 3 sekundach rozrzuca wszystko w pobliżu i trzęsie obrazem:

```lua
function BeginPlay(self)
    Engine.after(3, function()
        local x, y, z = self:get_position()
        World.explode(x, y, z, 8, 14)
        for _, gracz in ipairs(World.players()) do
            if self:distance_to(gracz) < 15 then gracz:shake(1.5, 0.6) end
        end
        self:destroy()
    end)
end
```

**Przeciwnik**, który idzie za graczem i omija ściany:

```lua
local droga, czas = nil, 0

function Tick(self, dt)
    local gracz = World.local_player()
    if not gracz then return end
    local x, y, z = self:get_position()

    -- Szukanie drogi kosztuje, więc tylko 2 razy na sekundę.
    czas = czas - dt
    if czas <= 0 then
        czas = 0.5
        local gx, gy, gz = gracz:get_position()
        droga = World.find_path(x, y, z, gx, gy, gz, 0.4, 1.8)
    end

    local punkt = droga and droga[1]
    if not punkt then return end
    local dx, dz = punkt.x - x, punkt.z - z
    local daleko = math.sqrt(dx * dx + dz * dz)
    if daleko < 0.2 then
        table.remove(droga, 1)
    else
        local krok = 2.5 * dt / daleko
        self:translate(dx * krok, 0, dz * krok)
        self:set_rotation_deg(0, math.deg(math.atan(-dx, -dz)), 0)
    end
end
```

**Dzień i noc:**

```lua
function Tick(self, dt)
    local dzien = Engine.time() / 120            -- doba trwa 2 minuty
    World.set_sun_angles(math.sin(dzien * 2 * math.pi) * 60, dzien * 360)
end
```

## Zdarzenia

Silnik woła te funkcje, gdy coś się stanie. Wystarczy napisać je w skrypcie aktora.

| Funkcja | Kiedy |
|---|---|
| `BeginPlay(self)` | raz, na początku |
| `Tick(self, dt)` | przy każdym kroku gry |
| `EndPlay(self)` | na końcu gry albo gdy aktor znika |
| `OnEnter(self, kto)` | `kto` wszedł w tę strefę **Trigger**. Gdy skrypt ma ten, kto wchodzi, dostaje strefę |
| `OnExit(self, kto)` | `kto` z niej wyszedł albo zniknął |
| `OnUse(self, gracz)` | gracz nacisnął `E`, patrząc na aktora z odległości do 3 m. W widoku zza pleców wystarczy stać do 3 m od niego |
| `OnMessage(self, nazwa, wartość, od_kogo)` | przyszła wiadomość z `aktor:send` lub `World.send` |

Strefa i rzecz, na którą się patrzy, potrzebują **RigidBodyComponent**. Tylko w widoku zza pleców `OnUse` działa bez niego.

`OnUse` działa też dla graczy z innych komputerów.

**Wiadomości.** Przycisk otwiera bramę, choć nic nie wie o jej skrypcie:

```lua
function OnUse(self, gracz)
    local brama = World.find_actor("Brama")
    if brama then brama:send("otworz", 2.5) end
end
```

W skrypcie bramy:

```lua
function OnMessage(self, nazwa, wartosc, od_kogo)
    if nazwa == "otworz" then
        local x, y, z = self:get_position()
        self:move_to(x, y + wartosc, z, 1.5)
    end
end
```

Wartością może być liczba, tekst, tabela lub `nil`. Wiadomość widzą tylko skrypty na tym samym urządzeniu.

## Aktor

Te funkcje ma `self` i każdy aktor z `World`.

### Miejsce

| Funkcja | Co robi |
|---|---|
| `self:get_name()` | nazwa |
| `self:get_position()` | `x, y, z` |
| `self:set_position(x, y, z)` | ustawia |
| `self:translate(dx, dy, dz)` | przesuwa o tyle |
| `self:get_rotation_deg()` | `pochylenie, obrót, przechył` w stopniach |
| `self:set_rotation_deg(pochylenie, obrót, przechył)` | ustawia. Drugi kąt kręci wokół osi pionowej |
| `self:rotate_euler_deg(dp, do, dr)` | obraca o tyle |
| `self:get_scale()`, `self:set_scale(x, y, z)` | skala |
| `self:look_at(x, y, z)` | obraca przodem (kierunek −Z) do miejsca |
| `self:distance_to(aktor)` | ile metrów do innego aktora |
| `self:exists()` | `false`, gdy aktor już zniknął |
| `self:destroy()` | usuwa aktora |

### Płynny ruch

Silnik sam prowadzi aktora, więc nie trzeba liczyć w `Tick`.

| Funkcja | Co robi |
|---|---|
| `self:move_to(x, y, z, sekundy = 1, jak = "smooth", potem = nil)` | jedzie w to miejsce |
| `self:turn_to(pochylenie, obrót, przechył, sekundy = 1, jak = "smooth", potem = nil)` | obraca się, krótszą drogą |
| `self:scale_to(x, y, z, sekundy = 1, jak = "smooth", potem = nil)` | rośnie lub maleje |
| `self:is_moving()` | czy coś z tego trwa |
| `self:stop_moving()` | zatrzymuje w miejscu |

`jak` to `"linear"` równo, `"smooth"` łagodnie z obu stron, `"in"` rozpędza się, `"out"` hamuje, `"back"` lekko przejeżdża cel, `"bounce"` odbija się na końcu, `"elastic"` drga jak sprężyna. `potem` to funkcja, którą silnik zawoła na końcu.

### Znaczniki

Słowa, po których skrypty znajdują aktorów, np. `wróg` albo `moneta`. W edytorze wpisuje się je w polu **Tags**.

| Funkcja | Co robi |
|---|---|
| `self:has_tag("moneta")` | czy ma znacznik |
| `self:add_tag("moneta")`, `self:remove_tag("moneta")` | dodaje i usuwa |

### Wiadomości

| Funkcja | Co robi |
|---|---|
| `aktor:send(nazwa, wartość = nil)` | woła `OnMessage` w jego skryptach |

### Wygląd

| Funkcja | Co robi |
|---|---|
| `self:set_visible(widać, komponent = wszystkie)` | pokazuje i chowa siatki, sznurki i światła |
| `self:set_mesh("skrzynia.glb")` | zmienia model |
| `self:set_material_color(r, g, b, a)` | kolor |
| `self:set_material{ ... }` | zmienia tylko podane: `r g b a`, `metallic`, `roughness`, `er eg eb` (kolor świecenia), `glow` (jego siła), `shadow` |
| `self:set_emissive(r, g, b, siła, komponent = pierwszy)` | świecenie |
| `self:set_detail_strength(siła, komponent = wszystkie)` | siła wzoru powierzchni |
| `self:set_veil(x, z, zasięg)` | siatka wygląda jak woda, od swojego środka w tym kierunku. Bez liczb wraca do siebie |
| `self:set_label(tekst)` | zmienia napis z **WorldLabelComponent** |
| `self:get_light(komponent = pierwszy)` | jasność światła albo `nil` |
| `self:set_light(r, g, b, jasność, komponent = pierwszy)` | kolor i jasność światła |
| `self:set_line(x1, y1, z1, x2, y2, z2, zwis, grubość, r, g, b, a)` | ustawia linię z `World.spawn_line`. Od zwisu można pominąć |
| `self:set_ocean{ ... }` | zmienia wodę: `wave_speed`, `wave_scale`, `wave_amp`, `opacity`, `shore_radius`, `lava_radius`, `lava_x`, `lava_z` |

### Fizyka

Działają na aktorach z **RigidBodyComponent**. Spadające przedmioty (**Dynamic**) można też przenosić przez `set_position`.

| Funkcja | Co robi |
|---|---|
| `self:apply_impulse(x, y, z)` | popycha |
| `self:set_velocity(x, y, z)` | ustawia prędkość, w metrach na sekundę |
| `self:set_body_mode(tryb)` | `"Fixed"`, `"Kinematic"` albo `"Dynamic"` |
| `self:overlaps()` | `true`, gdy ktoś jest w tej strefie **Trigger** |

### Dźwięk i cząstki

| Funkcja | Co robi |
|---|---|
| `self:play_sound(komponent = wszystkie, narastanie = 0)` | odtwarza dźwięki aktora |
| `self:stop_sound(komponent = wszystkie, ściszanie = 0)` | zatrzymuje |
| `self:set_sound_pitch(komponent, wysokość)` | zmienia wysokość i tempo w trakcie. `1` jest jak w nagraniu |
| `self:burst_particles(liczba = 16)` | wyrzuca cząstki od razu |
| `self:set_emitting(włączone, na_sekundę, x, y, z)` | włącza i kieruje. Po pierwszym wszystko można pominąć |

### Animacja

Działają na modelach z **AnimatorComponent**.

| Funkcja | Co robi |
|---|---|
| `self:play_animation(numer, w_kółko = true, tempo = 1, przejście = 0.2)` | płynnie przechodzi do animacji. Numery są od 0 |
| `self:set_animation_speed(tempo)` | zmienia tempo bez zaczynania od nowa |
| `self:set_anim_state(nazwa)` | przechodzi do stanu, np. `"Walk"` |
| `self:set_anim_param(nazwa, wartość)` | wartość, od której zależą przejścia między stanami |
| `self:move_bone(kość, ox, oy, oz, sx, sy, sz, px, py, pz)` | rusza jedną kością: obrót, skala, przesunięcie. Sama nazwa odkłada kość na miejsce |

## Gracz

Aktor gracza ma wszystko powyżej i jeszcze to:

| Funkcja | Co robi |
|---|---|
| `gracz:is_local()` | czy to gracz z tego urządzenia |
| `gracz:get_nick()` | imię gracza |
| `gracz:is_key_down("E")` | czy trzyma klawisz. Działa też dla graczy z innych komputerów |
| `gracz:hud(tekst)` | napis tylko dla niego. Trzeba go wołać w każdym `Tick` |
| `gracz:use_target()` | aktor, na którego patrzy z odległości do 3 m, albo `nil` |
| `gracz:set_speed(chód, bieg)` | prędkość w metrach na sekundę. Na początku 3.2 i 5.5 |
| `gracz:set_frozen(true)` | nie chodzi i nie rozgląda się |
| `gracz:look(obrót, pochylenie, przechył = 0)` | kieruje wzrok |
| `gracz:get_look()` | `obrót, pochylenie` |
| `gracz:get_feet_gap()` | o ile niżej trzeba narysować postać, żeby stopy dotykały ziemi |
| `gracz:shake(siła = 0.5, sekundy = 0.4)` | trzęsie jego obrazem. Siła jest w stopniach, a widać to na jego urządzeniu |
| `gracz:set_cursor_free(true)` | uwalnia kursor, żeby można było klikać |

**Kamera:**

| Funkcja | Co robi |
|---|---|
| `gracz:set_fov(stopnie)` | kąt widzenia |
| `gracz:set_camera_mode(zza_pleców, odległość, obrót, pochylenie, fov)` | widok zza pleców albo z oczu. Po pierwszym wszystko można pominąć |
| `gracz:get_camera_mode()` | tabela: `third_person`, `distance`, `yaw`, `pitch`, `fov`, `free_cursor` |
| `gracz:set_camera_view(x, y, z, dx, dy, dz, fov, za_graczem = 0)` | w widoku zza pleców: kamera z tego miejsca w tamto. Z `1` na końcu miejsca liczą się od gracza. Bez liczb wraca zwykła |

**Głos** (`get_voice`, `set_hearing`) opisuje [Gra wieloosobowa](wieloosobowa.md#rozmowa-głosowa).

## World

### Szukanie

| Funkcja | Co zwraca |
|---|---|
| `World.find_actor(nazwa)` | aktora albo `nil` |
| `World.find_by_tag(znacznik)` | listę aktorów ze znacznikiem |
| `World.find_near(x, y, z, promień, znacznik = wszystkie)` | listę aktorów w pobliżu, od najbliższego |
| `World.players()` | listę wszystkich graczy |
| `World.local_player()` | gracza z tego urządzenia albo `nil` |
| `World.overlaps(nazwa)` | listę aktorów w strefie **Trigger** o tej nazwie |
| `World.actor_count()` | liczbę aktorów |
| `World.is_host()` | czy to urządzenie prowadzi grę. W grze solo zawsze `true` |

### Patrzenie i droga

| Funkcja | Co zwraca |
|---|---|
| `World.raycast(x, y, z, kx, ky, kz, daleko)` | co trafia promień z miejsca w tym kierunku: tabela `actor`, `distance`, `x y z`, `nx ny nz` (kierunek powierzchni) albo `nil` |
| `World.raycast_cursor()` | gdzie kursor wskazuje wodę lub teren: `kind` (`"water"`, `"terrain"`), `distance`, `x y z` albo `nil`. Można podać miejsce na ekranie, od 0 do 1 |
| `World.look_at()` | aktora na środku ekranu, do 3 m, albo `nil` |
| `World.look_distance()` | odległość do niego |
| `World.find_path(x1, y1, z1, x2, y2, z2, promień, wysokość)` | listę punktów `{x, y, z}` omijającą nieruchome przeszkody albo `nil` |
| `World.get_terrain_height(x, z)` | wysokość terenu albo `nil` |
| `World.get_water_height(x, z)` | wysokość wody razem z falami albo `nil` |

Promień trafia w aktorów z **RigidBodyComponent**, w modele `.glb` wstawione w edytorze i w teren.

### Tworzenie obiektów

Każda z tych funkcji zwraca nowego aktora.

| Funkcja | Co tworzy |
|---|---|
| `World.spawn("Content/Skrzynia.adactor.json", x, y, z, nazwa = z pliku)` | kopię zapisanego aktora, z fizyką, skryptami i resztą |
| `World.spawn_cube(nazwa, x, y, z)` | sześcian bez fizyki |
| `World.spawn_sphere(nazwa, x, y, z)` | kulę bez fizyki |
| `World.spawn_mesh{ ... }` | model bez fizyki: `name`, `mesh`, `x y z`, `label` (imię nad nim), `label_height`, `animated`, `snow` (śnieg na nim), `over_water` |
| `World.spawn_point_light(nazwa, x, y, z, r, g, b, jasność, zasięg, cienie)` | lampę. Dwa ostatnie można pominąć |
| `World.spawn_particles{ ... }` | cząstki, opis niżej |
| `World.spawn_ocean(nazwa, wielkość = 640, wysokość = 0)` | wodę |
| `World.spawn_line(nazwa)` | linię. Ustawia ją `self:set_line` |

`mesh` to nazwa pliku z projektu (`"skrzynia.glb"`) albo bryła opisana tekstem:

| Tekst | Bryła |
|---|---|
| `shape:box:x:y:z` | prostopadłościan |
| `shape:sphere:promień:wysokość` | kula lub elipsoida |
| `shape:cylinder:góra:dół:wysokość` | walec, a z górą 0 stożek |
| `shape:torus:wewnętrzny:zewnętrzny` | obręcz |
| `shape:quad:x:y` | stojący prostokąt |

```lua
function BeginPlay(self)
    local slup = World.spawn_mesh{ name = "Słup", mesh = "shape:cylinder:0.2:0.3:4", x = 3, y = 2, z = 0 }
    slup:set_material{ r = 0.4, g = 0.25, b = 0.15, roughness = 0.9 }

    World.spawn_particles{
        name = "Ogień", x = 3, y = 4, z = 0,
        rate = 40, lifetime = 0.8, dy = 1, cone = 15, speed = 1.5, size = 0.2,
        r = 1, g = 0.6, b = 0.1, r2 = 1, g2 = 0.1, b2 = 0, card = 3, add = true,
    }
end
```

Pola `World.spawn_particles`:

| Pole | Znaczenie |
|---|---|
| `name`, `x y z` | nazwa i miejsce |
| `rate`, `lifetime`, `max` | ile na sekundę, ile sekund żyją, ile najwyżej naraz |
| `dx dy dz`, `cone` | kierunek i rozrzut w stopniach. `cone = 180`: równo na wszystkie strony, jak wybuch |
| `speed`, `speed_min` | największa i najmniejsza prędkość |
| `size`, `size_min` | największy i najmniejszy rozmiar |
| `ax ay az` | połowa pudełka, w którym powstają |
| `px py pz` | siła, która je ciągnie, np. `py = -9.8` |
| `drag` | jak mocno hamuje je powietrze, np. `2` |
| `streak` | smuga: kwadrat jest tak długi jak droga z tylu sekund, np. `0.06` |
| `r g b a`, `r2 g2 b2 a2` | kolor na początku i na końcu |
| `card` | 0 kostka, 1 kwadrat, 2 płatek, 3 obłok, 4 kula |
| `add` | `true`: świecą |
| `ramp` | kolory w czasie: `{ {kiedy, r, g, b, a}, ... }`, kiedy od 0 do 1 |
| `swell` | rozmiar w czasie: `{ {kiedy, ile razy}, ... }` |

### Niebo, mgła i słońce

| Funkcja | Co robi |
|---|---|
| `World.set_sun_angles(wysokość, strona)` | miejsce słońca, wysokość od −10 do 89 stopni |
| `World.set_sun_color(r, g, b, jasność)` | światło słońca |
| `World.set_sun_shadows(włączone)` | cienie słońca |
| `World.set_sky_tints(zr, zg, zb, hr, hg, hb, jasność)` | odcień góry nieba i horyzontu |
| `World.set_fog_density(gęstość)` | gęstość mgły |
| `World.set_fog(gęstość, r, g, b)` | mgła z kolorem. `0` ją wyłącza |

Drugi rodzaj nieba, prostszy, z kolorami ekranu. Włącza go pierwsza funkcja, a pozostałe działają tylko z nim:

| Funkcja | Co robi |
|---|---|
| `World.set_classic_sky(gr, gg, gb, hr, hg, hb, dr, dg, db, światło)` | kolory góry, horyzontu i dołu oraz ile światła daje niebo |
| `World.set_mist(x, y, z, px, py, pz, gęstość, opadanie, brzeg, r, g, b, sr, sg, sb, słońce = 1)` | pudełko mgły: środek, połowa rozmiaru, kolor i poświata |
| `World.set_ground_snow(x, y, z, ile)` | śnieg na terenie wokół miejsca, od 0 do 1 |
| `World.set_boot_prints(szerokość, długość, lista)` | ślady na śniegu: `x, y, z, kierunek w radianach, wyrazistość` jeden za drugim |

`World.set_hulls({x, z, kierunek, ...})` podaje łodzie, w których nie ma wody.

### Warstwa farby, brudu lub śniegu

Potrzebny jest aktor z **PaintLayerComponent**.

| Funkcja | Co robi |
|---|---|
| `World.paint(x, z, promień, ile)` | nakłada (do 1), a z ujemną liczbą ściera. Zwraca, ile metrów kwadratowych się zmieniło |
| `World.painted(x0, z0, x1, z1)` | ile metrów jest jeszcze pokrytych w prostokącie, a bez liczb wszędzie |
| `World.get_paint()`, `World.set_paint(tekst)` | cała warstwa jako tekst, np. do zapisu gry |

### Widok

`World.set_view(gracz)` pokazuje świat oczami innego gracza, a `World.set_view()` przestaje.

### Działanie na wszystko naraz

| Funkcja | Co robi |
|---|---|
| `World.explode(x, y, z, promień, siła = 10)` | rozrzuca przedmioty **Dynamic** i zwraca ich listę. Siła to prędkość w środku, w metrach na sekundę |
| `World.send(nazwa, wartość = nil)` | wysyła wiadomość do wszystkich skryptów |

## Input

| Funkcja | Co zwraca |
|---|---|
| `Input.is_key_down("E")` | czy klawisz jest wciśnięty na tym urządzeniu |
| `Input.mouse_delta()` | `x, y`: o ile przesunęła się myszka |

Klawisze: `W` `A` `S` `D` `Q` `E` `R` `F` `G` `B` `TAB` `SPACE` `SHIFT` `CTRL` (także klawisz C) `PAGEUP` `MOUSE1` `MOUSE2`. Na tablecie **JUMP** to `SPACE`, a przyciski **E** i **F** to te same litery. Gałka prowadzi gracza sama, ale nie wciska `W` `A` `S` `D`.

Pozostałe klawisze widzi [`menu.lua`](ekrany.md), które może przekazać je skryptom przez `Game.send`.

## Engine

| Funkcja | Co robi |
|---|---|
| `Engine.log(tekst)`, `Engine.warn(tekst)` | pisze w panelu **Log**. `print` też |
| `Engine.hud(tekst)` | napis na ekranie. Znika, gdy przestaniesz go wołać. Ze skryptu gracza widzi go tylko on |
| `Engine.show(nazwa, wartość)` | podaje wartość do `menu.lua`, jako `Game.shown[nazwa]` |
| `Engine.pop_events()` | odbiera to, co `menu.lua` wysłało przez `Game.send`: lista `{ name, value }` |
| `Engine.time()` | sekundy od początku gry |
| `Engine.after(sekundy, funkcja)` | woła funkcję raz, za tyle sekund. Zwraca numer |
| `Engine.every(sekundy, funkcja)` | woła ją co tyle sekund. Zwraca numer |
| `Engine.cancel(numer)` | odwołuje jedno i drugie |
| `Engine.set_speed(0.3)` | zwolnione tempo. `1` to zwykłe, `0` zatrzymuje grę, najwięcej 4. Tylko na tym urządzeniu |
| `Engine.fps()`, `Engine.frame_ms()` | klatki na sekundę i czas klatki |
| `Engine.load_level("Scenes/Sklep.adworld.json")` | przenosi wszystkich na inną scenę |
| `Engine.restart_level()` | zaczyna scenę od nowa |
| `Engine.read_json("Content/przedmioty.json")` | wczytuje plik jako tabelę albo `nil` |
| `Engine.require("Content/pomoc.lua", ...)` | uruchamia inny plik i zwraca to, co on zwróci |
| `Engine.listen()` | włącza [rozmowę głosową](wieloosobowa.md#rozmowa-głosowa) |
| `Engine.set_quality(jakość)` | `"low"`, `"medium"`, `"high"`, `"ultra"` |
| `Engine.set_bloom(tak)`, `Engine.set_ssao(tak)`, `Engine.set_taa(tak)` | poświata, cienie w zakamarkach, wygładzanie |
| `Engine.set_exposure(ev)` | jasność obrazu, od −4 do 4 |
| `Engine.graphics()` | tabela: `bloom`, `ssao`, `taa`, `exposure` |

Wspólny kod trzymaj w osobnym pliku. `Content/pomoc.lua`:

```lua
local pomoc = {}

function pomoc.odleglosc(a, b)
    local ax, ay, az = a:get_position()
    local bx, by, bz = b:get_position()
    return math.sqrt((ax - bx) ^ 2 + (ay - by) ^ 2 + (az - bz) ^ 2)
end

return pomoc
```

W skrypcie aktora: `local pomoc = Engine.require("Content/pomoc.lua")`.

## Zapis gry

`Save.nazwa = wartość` zostaje na następny raz. Wartość to liczba, tekst albo `true`/`false`, a `nil` ją usuwa.

```lua
function BeginPlay(self)
    Save.uruchomienia = (Save.uruchomienia or 0) + 1
    Engine.log("Grasz po raz " .. Save.uruchomienia)
end
```

Zapis istnieje, gdy gra zaczęła się z zapisem wybranym w [`menu.lua`](ekrany.md#zapisy). Bez tego wartości trwają tylko do końca gry. Zapisuje tylko gospodarz: u pozostałych graczy każde `Save.nazwa` to `nil`. Ostatnia chwila na zapis jest w `EndPlay`.

## Net

Internet i wartości pamiętane na urządzeniu. Działa też w `menu.lua`, a dane są wspólne.

| Funkcja | Co robi |
|---|---|
| `Net.http(metoda, adres, nagłówki, treść)` | wysyła zapytanie i zwraca jego numer. Dwa ostatnie można pominąć |
| `Net.response(numer)` | `nil`, dopóki trwa, potem raz: `{ ok, status, body, error }` |
| `Net.connect(adres)` | otwiera WebSocket i zwraca numer |
| `Net.poll(numer)` | co się wydarzyło: lista `{ kind, data }`, gdzie `kind` to `open`, `message` lub `close` |
| `Net.send(numer, tekst)`, `Net.close(numer)` | wysyła i zamyka |
| `Net.parse(tekst)`, `Net.json(wartość)` | z JSON na tabelę i odwrotnie |
| `Net.array(tabela)` | oznacza tabelę jako listę, żeby pusta była `[]`, a nie `{}` |
| `Net.set(nazwa, tekst)`, `Net.get(nazwa)` | pamięta tekst na tym urządzeniu, także po zamknięciu gry |
| `Net.remember(nazwa, tekst)`, `Net.recall(nazwa)` | pamięta tylko do zamknięcia gry |
| `Net.backup(nazwa, tekst)` | odkłada kopię ważnych danych do pliku i zwraca jego miejsce |
| `Net.time()` | sekundy od 1970 roku |
| `Net.date()` | `rok, miesiąc, dzień, godzina, minuta, sekunda` |
| `Net.open_url(adres)` | otwiera stronę w przeglądarce |
| `Net.has_browser()` | czy jest gdzie ją otworzyć |
| `Net.qr(tekst)` | kod QR jako lista wierszy, `#` to ciemne pole |
| `Net.random_hex()` | 32 losowe znaki |

```lua
local zapytanie

function BeginPlay(self)
    zapytanie = Net.http("GET", "https://example.com/wyniki.json")
end

function Tick(self, dt)
    local odpowiedz = zapytanie and Net.response(zapytanie)
    if odpowiedz then
        zapytanie = nil
        if odpowiedz.ok then
            Engine.log("Przyszło: " .. #odpowiedz.body .. " znaków")
        else
            Engine.warn("Nie udało się: " .. odpowiedz.status .. " " .. odpowiedz.error)
        end
    end
end
```

**Nie wpisuj haseł ani kluczy do skryptów.** Gracz może je z gry wydobyć.

Do własnego przesyłania głosu przez WebSocket służą: `Net.voice(włączony)`, `Net.voice_level()`, `Net.voice_take()` (lista nagranych kawałków), `Net.voice_hear(kto, kawałek)`, `Net.voice_place(kto, x, y, z, głośność)` i `Net.voice_forget(kto)`. Zwykła [rozmowa głosowa](wieloosobowa.md#rozmowa-głosowa) ich nie potrzebuje.
