# Komponenty i ustawienia świata

Scena składa się z **aktorów**. Aktor sam w sobie ma nazwę, miejsce, obrót i skalę. Wszystko inne dają mu **komponenty**: siatka go rysuje, bryła daje mu fizykę, skrypt życie.

Komponent dodaje się w **Details**, przyciskiem **+ Add** obok **Components**. Nazwa w polu **Component Name** przydaje się w skryptach, np. `self:play_sound("Silnik")`.

**Jednostki:** metry, stopnie, kilogramy, sekundy. Oś **Y** wskazuje w górę, a przód obiektu to **−Z**. Kolory mają wartości od 0 do 1.

## Wygląd

### StaticMeshComponent
Model 3D albo prosta bryła.

| Pole | Znaczenie |
|---|---|
| **Mesh** | prosta bryła: Cube, Sphere, Plane, Cylinder, Torus |
| **Mesh Asset** | model `.glb` z projektu, zamiast bryły |
| **Use glTF materials** | kolory i tekstury z modelu |
| **Cast Shadow** | czy rzuca cień |

Materiał (**PBR Material**):

| Pole | Znaczenie |
|---|---|
| **Apply Preset** | gotowe materiały: złoto, drewno, marmur, beton, lakier, rdza i inne |
| **Metallic** | 0 zwykły materiał, 1 metal |
| **Roughness** | 0 lustro, 1 mat |
| **Emissive**, **Emissive Strength** | kolor i siła własnego świecenia |
| **ClearCoat** | warstwa lakieru |
| **Sheen**, **Subsurface** | meszek jak na aksamicie, prześwitywanie jak w skórze lub wosku |
| **Surface Pattern** | wzór bez tekstury: kafelki, drewno, marmur, lawa, śnieg i inne |
| **Base Color Map**, **Normal Map**, ... | tekstury |
| **UV Tiling** | ile razy powtórzyć teksturę |
| **Sharp pixel filter** | ostre piksele, do grafiki pikselowej |

### PointLightComponent, SpotLightComponent, DirectionalLightComponent
Lampa we wszystkie strony, reflektor i słońce.

| Pole | Znaczenie |
|---|---|
| **Intensity** | jasność |
| **Radius** | jak daleko świeci, w metrach |
| **Cast Shadows** | cienie. Ładne, ale kosztowne |
| **Inner / Outer Angle** | stożek reflektora: pełna jasność i jej koniec |
| **Half Brightness At** | odległość, na której reflektor słabnie o połowę |

Naraz widać najwyżej 32 lampy i 16 reflektorów, a cienie rzucają 2 lampy i 4 reflektory. Kierunek słońca ustawia się w **World**, nie obrotem aktora. Obrót liczy się tylko w świetle słonecznym dodanym jako sam komponent.

### CameraComponent
Kamera sceny. **FOV** to kąt widzenia, a **Primary Camera** wybiera główną. Kamera gracza ma pierwszeństwo.

### ParticleComponent
Iskry, dym, deszcz. **Rate** to liczba cząstek na sekundę, **Lifetime** czas życia, a dalej: rozmiar, grawitacja i kolor na końcu. Więcej możliwości daje [`World.spawn_particles`](skrypty.md#tworzenie-obiektów).

### WorldLabelComponent
Napis w scenie. W grze pokazują się tylko imiona, czyli napisy z `World.spawn_mesh{ label = ... }`. Pozostałe widać tylko w edytorze.

### StrandsComponent
Frędzle, liny i włosy, które się bujają. Liczba, długość, grubość, rozstaw i sztywność.

### PaintLayerComponent
Warstwa brudu, śniegu lub farby na podłodze, którą można ścierać i nakładać z [`World.paint`](skrypty.md#warstwa-farby-brudu-lub-śniegu).

### AnimatorComponent
Animacje z modelu `.glb`. **Clip Index** to numer animacji, liczony od 0. **Add Idle / Walk states** dodaje przechodzenie między staniem a chodem.

## Fizyka

### RigidBodyComponent

| Pole | Znaczenie |
|---|---|
| **Body Mode** | **Fixed** nieruchome (podłoga, ściany), **Dynamic** spada i się odbija, **Kinematic** rusza nim tylko skrypt |
| **Collider Shape** | kształt: Cuboid, Sphere, Capsule, Convex Hull (z modelu, uproszczony), Triangle Mesh (dokładny, tylko dla nieruchomych) |
| **Half Extents** | **połowa** rozmiaru, mnożona przez skalę aktora |
| **Mass**, **Friction**, **Restitution** | masa, tarcie, sprężystość |
| **Lock Rotation** | nie przewraca się |
| **Trigger** | wszystko przez to przechodzi, a skrypt dowiaduje się z [`OnEnter` i `OnExit`](skrypty.md#zdarzenia), kto wszedł i wyszedł. Zauważa graczy i rzeczy **Dynamic** oraz **Kinematic** |

Model `.glb` bez tego komponentu jest nieruchomą przeszkodą o swoim dokładnym kształcie. Prosta bryła bez niego nie zatrzymuje niczego.

Kształty pokazuje **Show colliders** w menu.

### Gracz
**+ Add → Player (first person)** wstawia gotowego gracza: chodzenie, bieg, skok, kucanie i rozglądanie. Ustawienia to **Walk Speed**, **Sprint Speed** i **Mouse Sensitivity**. Widok zza pleców włącza skrypt: `gracz:set_camera_mode(true)`.

Sterowanie: `W` `A` `S` `D`, `Shift` bieg, spacja skok, `Ctrl` lub `C` kucanie. Na tablecie gałka i **JUMP**. Miejsce gracza to środek jego ciała, nie stopy.

## Dźwięk

### AudioSourceComponent

| Pole | Znaczenie |
|---|---|
| **Clip Path** | plik, np. `Content/Audio/drzwi.ogg` |
| **Volume**, **Pitch** | głośność i wysokość |
| **Looping** | w kółko |
| **Play On Start** | od razu po starcie gry |
| **Min / Max Distance** | gdzie słychać go w pełni, a gdzie już wcale |

## Skrypt

### LuaScriptComponent
**Script File** to plik `.lua` z projektu. Bez pliku działa tekst z pola poniżej. Aktor może mieć kilka skryptów. Opis funkcji: [Skrypty Lua](skrypty.md).

## Teren i woda

- **TerrainComponent**: teren, zwykle wstawiany przez **+ Add → Landscape**. Rzeźbienie opisuje [Edytor](edytor.md#teren). **Auto-Slope** sam kładzie skałę na stromych zboczach.
- **Woda i linie** nie mają przycisku. Tworzy je skrypt: `World.spawn_ocean` i `World.spawn_line`.

## Świat

Panel **World** dotyczy całej sceny i zapisuje się razem z nią.

| Grupa | Ustawienia |
|---|---|
| **Sky Atmosphere** | **Sun Elevation** wysokość słońca (poniżej 0 jest noc), **Sun Azimuth** jego strona, odcienie nieba i horyzontu, mgiełka |
| **Exponential Height Fog** | mgła: gęstość, wysokość, kolor |
| **Post-Process** | **Exposure (EV)** jasność obrazu, **Contrast**, **Saturation**, **HDR Bloom** poświata, **GTAO** cienie w zakamarkach, **TAA** wygładzanie krawędzi, **Vignette**, **Film Grain** |
| **Retro look** | **Pixel Rows** duże piksele, **Color Levels** mniej kolorów, **Dithering** kropki, **Lens Distortion** wypukły ekran |

Na tablecie najwięcej kosztują: cienie lamp, **GTAO**, **Screen reflections** i **Volumetric light**.
