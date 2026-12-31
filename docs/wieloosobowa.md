# Gra wieloosobowa

Jeden gracz jest **gospodarzem**: jego urządzenie liczy scenę i skrypty. Pozostali dołączają kodem. Każdy porusza się u siebie bez opóźnienia, a innych widzi płynnie.

**Gdzie działa:** pokoje przez internet działają w programie na Windows i potrzebują kluczy (niżej). Bez kluczy pokój działa na jednym komputerze, w kilku oknach, z kodem `LOCAL`. Na Linuksie, Androidzie i na stronie pokojów przez internet nie ma, ale skrypty mogą łączyć się z własnym serwerem przez [`Net.connect`](skrypty.md#net).

## Scena

Wstaw tylu graczy (**+ Add → Player**), ile ma być miejsc. Pierwszy należy do gospodarza, następne do kolejnych osób.

## Pokój w `menu.lua`

```lua
local kod = ""

function Draw(dt)
    if Game.state == "menu" then
        kod = (kod .. Screen.typed):upper():sub(1, 8)
        if Screen.pressed("BACKSPACE") then kod = kod:sub(1, -2) end
        Screen.text("Kod: " .. kod, 800, 400, 60, "#FFFFFF", { align = "center" })
        Screen.text("F1: załóż pokój   Enter: dołącz", 800, 480, 30, "#AAAAAA", { align = "center" })
        if Screen.pressed("F1") then Game.host("Ola") end
        if Screen.pressed("ENTER") and kod ~= "" then Game.join(kod, "Ania") end
        if Game.problem then Screen.text(Game.problem, 800, 560, 30, "#FF8080", { align = "center" }) end

    elseif Game.state == "room" then
        Screen.text("Pokój " .. (Game.code or "..."), 800, 300, 60, "#FFFFFF", { align = "center" })
        for miejsce, imie in pairs(Game.players) do
            Screen.text(miejsce .. ". " .. imie, 700, 360 + miejsce * 40, 30, "#FFFFFF")
        end
        if Game.is_host and Screen.pressed("ENTER") then Game.start() end
    end
end
```

| Nazwa | Znaczenie |
|---|---|
| `Game.host(imię, id_zapisu)` | zakłada pokój. [Zapis](ekrany.md#zapisy) można pominąć |
| `Game.join(kod, imię)` | dołącza |
| `Game.start()` | gospodarz zaczyna grę |
| `Game.leave()` | wychodzi |
| `Game.code` | kod pokoju |
| `Game.players` | imiona według miejsc, od 1 |
| `Game.seats`, `Game.seat` | ile jest miejsc i które jest moje |
| `Game.is_host` | czy jestem gospodarzem |
| `Game.online` | czy działają pokoje przez internet |
| `Game.problem` | dlaczego się nie udało: `full`, `no_room`, `host_left`, `other_version`, `other_level`, `same_computer`, `room_here` (na tym komputerze jest już pokój), `offline` |

## Shared

Gospodarz ustawia, wszyscy czytają. Wartość to liczba, tekst do 100 znaków albo `true`/`false`, a `nil` ją usuwa.

```lua
function Tick(self, dt)
    if World.is_host() then
        Shared.czas = math.max(0, (Shared.czas or 60) - dt)
    end
    Engine.show("czas", Shared.czas or 0)
end
```

U pozostałych graczy zmiana `Shared` kończy się błędem, dlatego jest tu `World.is_host()`.

- `gracz:is_key_down("E")` mówi gospodarzowi, co wciska każdy gracz, także na innym komputerze. `Input.is_key_down` widzi tylko to urządzenie.
- `Save` zapisuje gospodarz.
- `Engine.load_level` i `Engine.restart_level` działają u gospodarza i zabierają wszystkich. `Shared` zaczyna wtedy puste.

```lua
function Tick(self, dt)
    if not World.is_host() then return end
    for _, gracz in ipairs(World.players()) do
        if gracz:is_key_down("E") then
            gracz:hud(gracz:get_nick() .. ", trzymasz E")
        end
    end
end
```

## Rozmowa głosowa

`Engine.listen()` w skrypcie włącza mikrofon. Głos słychać z miejsca, w którym stoi gracz. **Nic nie jest nagrywane.**

| Funkcja | Co robi |
|---|---|
| `gracz:get_voice()` | jak głośno mówi, od 0 do 1 |
| `gracz:set_hearing(głośność, stłumienie = 0, z_miejsca = true)` | jak go tu słychać. `nil` jako głośność zostawia to odległości, stłumienie 1 brzmi jak zza ściany |

Daj graczom wyłącznik: `Game.set_microphone(false)`.

## Klucze do pokojów przez internet

Pokoje działają przez Epic Online Services, a gracze nie potrzebują konta Epic. W [portalu dla twórców](https://dev.epicgames.com/portal) utwórz produkt i wpisz jego dane do `online.json` w folderze projektu:

```json
{
  "product_id": "...",
  "sandbox_id": "...",
  "deployment_id": "...",
  "client_id": "...",
  "client_secret": "..."
}
```

Bibliotekę `EOSSDK-Win64-Shipping.dll` z paczki EOS C SDK połóż w folderze projektu.

**Nie wysyłaj `online.json` do publicznego repozytorium.** W tym jest pomijany przez `.gitignore`, w repozytorium swojej gry dopisz go sam.
