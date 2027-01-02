# Zmiany

## 0.1.6

- **Gry nie zamykają już programu na Windows.** Gdy gra zmieniała synchronizację pionową (VSync), DirectX 12 odmawiał i wszystko się wyłączało.
- Zmiana rozmiaru okna, na którą karta graficzna się nie zgodzi, nie wyłącza już edytora.

## 0.1.5

**Nowe funkcje skryptów** ([opis i przykłady](https://github.com/TheSmOLlix/AfterDayEditor/blob/main/docs/skrypty.md))

- **Zdarzenia:** `OnUse` (gracz nacisnął E), `OnEnter` i `OnExit` (ktoś wszedł do strefy lub z niej wyszedł), `OnMessage` (wiadomość od innego skryptu). Drzwi to teraz kilka linijek.
- **Minutniki:** `Engine.after`, `Engine.every` i `Engine.cancel`.
- **Płynny ruch:** `self:move_to`, `self:turn_to` i `self:scale_to`, z odbiciem, sprężyną i innymi stylami.
- **Szablony:** `World.spawn` tworzy kopie zapisanego obiektu razem z fizyką i skryptami. Obiekt ze sceny zapisuje przycisk **Save as template** na liście obiektów.
- **Znaczniki:** pole **Tags** w edytorze, a w skryptach `World.find_by_tag` i `World.find_near`.
- **Efekty:** `World.explode` rozrzuca przedmioty, `gracz:shake` trzęsie obrazem, `Engine.set_speed` zwalnia czas.
- **Podpowiedzi przy pisaniu** są przy kursorze, znają wszystkie funkcje silnika i mówią, co robią.

**Szybciej**

- Skrypty i fizyka w dużych scenach: 2000 skryptów z 14,9 do 4,3 ms na klatkę, 4000 ścian z 4,1 do 1,6 ms.
- Rysowanie: tego, czego nie widać i czego cień nie wpada w obraz, silnik już nie przygotowuje. 10 000 obiektów poza widokiem to 2,6 zamiast 10,5 ms pracy procesora. Pomiary są z komputera.

**Poprawki**

- **Odbicia** pokazują to, co naprawdę stoi wokół. Wcześniej powtarzały widok z kamery, a niebo było w nich czarne, przez co sceny były ciemniejsze.
- Lustrzane powierzchnie nie mają już kręgów.
- `gracz:use_target()` i strefy **Trigger** działają dla gracza. Wcześniej wzrok zatrzymywał się na nim samym, a nieruchome strefy go nie widziały.
- `set_position` przenosi też spadające przedmioty.
- `print` pisze w logu sam tekst, a błąd w skrypcie pojawia się raz, a nie w każdej klatce.
- `EndPlay` działa od razu, gdy aktor znika.
- Lista plików nie przesuwa się już pod palcem. Drugie dotknięcie trafiało w **Delete**.

## 0.1.4

- **Klawiatura systemowa do tokena GitHuba.** Na tablecie dotknięcie pola otwiera okienko Androida ze zwykłą klawiaturą tabletu i jego wklejaniem.

## 0.1.3

- **Wklejanie na tablecie działa.** Klawisz **Paste** na klawiaturze edytora wkleja teraz to, co skopiowano w przeglądarce i innych programach, a **Copy** i **Cut** działają także w drugą stronę.
- **Przycisk Paste** przy polu na token GitHuba.

## 0.1.2

- **GitHub w edytorze.** Zaloguj się, wybierz repozytorium i plik projektu gry, a edytor ją pobierze i otworzy. Działa na tablecie, na Windows i na Linuksie. [Opis krok po kroku](https://github.com/TheSmOLlix/AfterDayEditor/blob/main/docs/github.md).
- **Aktualizacje gry z GitHuba:** pobierają się tylko zmienione pliki. Mogą też przychodzić same.
- **Wysyłanie zmian** z edytora: zaznacz pliki, napisz, co się zmieniło, i naciśnij **Send**.
- **Nic nie ginie:** gdy ten sam plik zmienił się tu i na GitHubie, edytor pyta, który zostawić, i odkłada kopię.
- **Klucze i hasła** są rozpoznawane i nie wysyłają się same.
- **Cząstki:** nowe pola `drag` (hamowanie w powietrzu) i `streak` (smugi iskier), a wybuchy lecą równo na wszystkie strony.

## 0.1.1

- **Dokumentacja** po polsku: pierwsza gra krok po kroku, edytor, komponenty, wszystkie funkcje Lua, menu gry, gra wieloosobowa i wydawanie gry.
- **Nowym plikom można nadać nazwę.** Wcześniej stuknięcie w pole **Name** zamykało menu.
- **Menu ☰ zostaje otwarte**, gdy zmienia się wielkość przycisków i inne ustawienia.
- **Gracz nie utyka w podłodze**, gdy gra ma około 30 klatek na sekundę lub mniej.

## 0.1.0

Pierwsza wersja edytora jako osobnego programu na Androida, Windows i Linuksa.

- **Widok dla tabletów:** duże przyciski, wysuwane panele, układ poziomy i pionowy.
- **Kamera palcami:** rozglądanie, przesuwanie dwoma palcami, szczypanie, gałka do lotu.
- **Wybieranie obiektów stuknięciem** i nowe uchwyty do przesuwania, obracania i skalowania, także w skokach. Działa też myszką.
- **Własna klawiatura ekranowa** ze znakami do programowania i polskimi literami.
- **Edytor skryptów i plików tekstowych**, wybieranie tekstur, skryptów i dźwięków z listy.
- **Nowy ekran projektów** z szablonem gotowym do grania.
- **Import plików** z przeglądarką folderów.
- **Granie w edytorze** na całym ekranie z przyciskami dotykowymi.
- **Przywracanie niezapisanej sceny**, gdy system zamknie edytor.
