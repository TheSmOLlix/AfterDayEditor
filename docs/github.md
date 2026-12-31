# GitHub

Projekt może leżeć w repozytorium na GitHubie. Edytor pobiera go stamtąd, aktualizuje i wysyła Twoje zmiany. Nie potrzeba do tego programu `git`, więc działa to też na tablecie.

![Okno GitHub w edytorze](github.png)

Okno otwiera **From GitHub...** na ekranie projektów, **☰ → GitHub** albo przycisk **GitHub** w układzie dla myszki.

## Logowanie

### Tokenem

1. **Make a token** otwiera stronę GitHuba z wypełnionym formularzem. Trzeba być na niej zalogowanym.
2. W **Repository access** wybierz **Only select repositories** i repozytorium swojej gry. Naciśnij **Generate token** i skopiuj token.
3. W edytorze naciśnij **Paste** albo dotknij pola: na tablecie otwiera się wtedy klawiatura systemowa. Potem naciśnij **Sign in**.

Taki token widzi tylko wybrane repozytoria i traci ważność w dniu, który podaje formularz. **One for all repositories** robi starszy rodzaj tokena, do wszystkich repozytoriów.

> Token jest jak hasło. Edytor trzyma go tylko na tym urządzeniu, poza projektami, i wysyła go tylko do GitHuba. Nie wysyłaj go nikomu. **Sign out** usuwa go z urządzenia, a całkiem unieważnia go strona [Settings → Developer settings](https://github.com/settings/tokens).

### Kodem

Edytor pokazuje krótki kod, a Ty wpisujesz go na stronie GitHuba. Najpierw GitHub musi poznać edytor, wystarczy raz:

1. **Make an app** otwiera formularz aplikacji OAuth. Nazwa i adresy mogą być dowolne, na przykład adres Twojego profilu.
2. Zaznacz **Enable Device Flow** i zapisz.
3. Skopiuj **Client ID** do edytora i naciśnij **Get a code**.

Client ID nie jest tajny. Kto sam buduje edytor, może wpisać go na stałe: jako zmienną `AFTERDAY_GITHUB_CLIENT_ID` przy budowaniu, a na GitHubie w **Settings → Secrets and variables → Actions → Variables**.

### Bez logowania

Publiczne repozytorium wystarczy wpisać jako `właściciel/nazwa`. Można je pobierać i aktualizować, ale nie wysyłać do niego zmian.

## Wybór gry

1. Wybierz repozytorium z listy.
2. Wybierz gałąź, jeśli gra nie leży w głównej.
3. Edytor pokazuje wszystkie pliki `afterday.project` w repozytorium. Wybierz ten od swojej gry.

Pobierany jest tylko folder tego projektu. Trafia do `AfterDayEditor` i od razu się otwiera.

**Gra jest tylko na tym urządzeniu?** Otwórz ją, wejdź w **GitHub**, wybierz repozytorium, wpisz folder w **Or put ... into this repository** i naciśnij **Connect**. Potem wyślij pliki przez **Send**. Puste repozytorium musi mieć najpierw choć jeden plik, na przykład README.

## Aktualizacje

Edytor pyta GitHuba o nowości przy otwarciu projektu, co 5 minut i po naciśnięciu **Look for changes**. Kropka przy ☰ i liczba przy **GitHub** mówią, że coś czeka.

- **Update** pobiera tylko te pliki, które się zmieniły, i wczytuje projekt od nowa.
- **Update by itself** robi to samo bez pytania. Czeka, aż skończysz grę i zapiszesz scenę.
- **Ten sam plik zmieniony tu i na GitHubie:** nic się nie dzieje, dopóki nie wybierzesz. **Keep mine** zostawia Twoje pliki, **Take those from GitHub** bierze tamte, a Twoje odkłada do `.adgit/backup` w folderze projektu.

## Wysyłanie zmian

Lista **Your changes** pokazuje, co jest inne niż na GitHubie: `+` nowe, `•` zmienione, `−` usunięte. Liczy się to, co zapisane.

1. Odznacz pliki, których nie chcesz wysłać.
2. Napisz, co się zmieniło.
3. Naciśnij **Send**. Powstaje z tego jeden commit.

- `⟲` cofa zmianę jednego pliku.
- Plików z `.gitignore` nie ma na liście.
- Pliki, które wyglądają na klucze i hasła, są odznaczone i mają znak `⚠`.
- Gdy na GitHubie jest coś nowszego w projekcie, najpierw trzeba zrobić **Update**. Edytor nigdy nie nadpisuje cudzych zmian na siłę.
- Pliki `.meta` wysyłaj razem z resztą.

**Disconnect** rozdziela projekt i GitHuba. Pliki zostają w obu miejscach.

## Granice

- Największy plik ma 100 MB.
- Pliki w Git LFS przychodzą jako same odnośniki.
- Nowe gałęzie i pull requesty robi się na stronie GitHuba.
- Firmowy GitHub: ustaw zmienną `GITHUB_API_URL` przed startem edytora.

## Częste kłopoty

| Napis | Co zrobić |
|---|---|
| **GitHub does not accept this sign-in** | token wygasł albo jest źle skopiowany: zrób nowy |
| **GitHub has no such thing, or this sign-in may not see it** | przy tworzeniu tokena wybierz też to repozytorium |
| **GitHub does not allow it** | token nie ma prawa zapisu: **Contents** musi mieć **Read and write** |
| **There is no file afterday.project in this branch** | wybierz inną gałąź albo wyślij projekt przez **Connect** |
| **GitHub asks to wait** | zbyt wiele pytań w godzinie. Po zalogowaniu wolno znacznie więcej |
