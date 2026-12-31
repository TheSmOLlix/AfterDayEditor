# Pierwsza gra

Zrobisz małą grę: gracz chodzi po planszy i zbiera gwiazdki. Wystarczy tablet, komputer nie jest potrzebny.

## 1. Nowy projekt

1. Na pierwszym ekranie wybierz **Ready to play**.
2. Wpisz nazwę i naciśnij **Create**.

Dostajesz podłogę, słońce, kilka klocków i gracza. Naciśnij **▶ Play**, żeby się przejść, i **⏹ Stop**, żeby wrócić. Po zatrzymaniu scena wygląda tak jak przed grą.

## 2. Skrypt

1. Otwórz panel **Files**, naciśnij **+ Add**, wpisz nazwę `Gwiazdki` i wybierz **New Script**.
2. Zastąp to, co jest w oknie, tym skryptem:

```lua
local gwiazdki = {}
local zebrane = 0

-- Raz, na początku gry: ustaw 8 gwiazdek w kole.
function BeginPlay(self)
    for i = 1, 8 do
        local kat = i / 8 * 2 * math.pi
        local x, z = math.cos(kat) * 8, math.sin(kat) * 8
        local gwiazdka = World.spawn_sphere("Gwiazdka " .. i, x, 1, z)
        gwiazdka:set_scale(0.5, 0.5, 0.5)
        gwiazdka:set_material{ r = 1, g = 0.8, b = 0.1, er = 1, eg = 0.6, eb = 0, glow = 2 }
        gwiazdki[i] = gwiazdka
    end
end

-- 60 razy na sekundę: czy gracz stoi blisko którejś?
function Tick(self, dt)
    local gracz = World.local_player()
    if not gracz then return end

    local px, _, pz = gracz:get_position()
    for i = #gwiazdki, 1, -1 do
        local x, _, z = gwiazdki[i]:get_position()
        if (x - px) ^ 2 + (z - pz) ^ 2 < 1.2 ^ 2 then
            gwiazdki[i]:destroy()
            table.remove(gwiazdki, i)
            zebrane = zebrane + 1
        end
    end

    if #gwiazdki == 0 then
        Engine.hud("Wygrana!")
    else
        Engine.hud("Gwiazdki: " .. zebrane .. " / 8")
    end
end
```

3. Naciśnij **Save**, a potem **Close**.

## 3. Podłącz skrypt do sceny

Skrypt działa dopiero wtedy, gdy należy do jakiegoś obiektu.

1. **+ Add** na górnym pasku → **Empty Actor**. Możesz go nazwać `Gra`.
2. W panelu **Details**, obok **Components**, naciśnij **+ Add** → **LuaScriptComponent**.
3. Przy **Script File** naciśnij 📂 i wybierz `Content/Gwiazdki.lua`.
4. **Save** i **▶ Play**.

W lewym dolnym rogu widać licznik, a gwiazdki znikają, gdy na nie wejdziesz.

![Gra z gwiazdkami](gwiazdki.png)

## 4. Coś do zmiany

- `8` w pętli i w napisie: więcej gwiazdek.
- `1.2`: z jak daleka gracz je zbiera, w metrach.
- Ruch: wstaw to na koniec funkcji `Tick`, przed jej ostatnie `end`, a gwiazdki będą się unosić.

```lua
for i, gwiazdka in ipairs(gwiazdki) do
    local x, _, z = gwiazdka:get_position()
    gwiazdka:set_position(x, 1 + math.sin(Engine.time() * 2 + i) * 0.2, z)
end
```

Skrypt można zmieniać także podczas gry na komputerze: silnik wczytuje zapisany plik od nowa i zaczyna go od `BeginPlay`.

## Gdy coś nie działa

Otwórz panel **Log**. Błąd wygląda tak: `[Gra] Tick line 21: ...`. Mówi, który obiekt, która funkcja i która linia. Skrypt z błędem stoi, dopóki go nie poprawisz.

Dalej: [wszystkie funkcje Lua](skrypty.md) · [własne menu gry](ekrany.md) · [komponenty](komponenty.md)
