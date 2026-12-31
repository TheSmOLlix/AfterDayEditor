//! What a tester may see instead of the finished picture, and what a frame consists of.
//!
//! The shaders know the views by their numbers (`VIEW` in `pbr.wgsl`, `ocean.wgsl` and `line.wgsl`,
//! `params.edges.y` in `tonemap.wgsl`). A game for players never sets any of this.

use ad_core::Vec3;

use crate::renderer::CameraView;

/// The tools are part of this program: the shader of the finished picture knows `Filter` too.
pub const TOOLS: bool = cfg!(feature = "debug_views");

macro_rules! numbered {
    ($(#[$about:meta])* $name:ident { $first:ident = $n0:literal, $l0:literal, $h0:literal; $($item:ident = $number:literal, $label:literal, $hint:literal;)* }) => {
        $(#[$about])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
        pub enum $name { #[default] $first = $n0, $($item = $number,)* }
        impl $name {
            pub const ALL: &'static [Self] = &[Self::$first, $(Self::$item),*];
            pub fn label(self) -> &'static str { match self { Self::$first => $l0, $(Self::$item => $label),* } }
            pub fn hint(self) -> &'static str { match self { Self::$first => $h0, $(Self::$item => $hint),* } }
        }
    };
}

numbered! {
    /// What the surfaces show.
    View {
        Lit = 0, "Normalny (lit)", "Obraz taki jak w grze.";
        Unlit = 1, "Bez światła (unlit)", "Same kolory i tekstury, bez światła, cieni i mgły.";
        Lighting = 2, "Samo światło", "Wszystko jest szare: widać tylko światło i cienie.";
        Shadows = 3, "Tylko cienie", "Białe jest w słońcu, czarne w cieniu.";
        Sun = 4, "Światło słońca", "Tylko to, co daje słońce albo księżyc.";
        Lamps = 5, "Światło lamp", "Tylko lampy i reflektory.";
        Ambient = 6, "Światło otoczenia", "Tylko światło z nieba.";
        Reflections = 7, "Odbicia", "Tylko to, co odbija się w powierzchniach.";
        Mirror = 8, "Lustro", "Wszystko jest z chromu: test odbić.";
        Emission = 9, "Świecenie", "Tylko to, co świeci samo.";
        Occlusion = 10, "Zacienienie kątów (AO)", "Ciemne zakamarki z tekstur i z SSAO.";
        Normals = 11, "Normalne", "Kierunek powierzchni razem z mapą normalnych.";
        MeshNormals = 12, "Normalne siatki", "Kierunek powierzchni samego modelu.";
        Facets = 13, "Trójkąty", "Każdy trójkąt ma płaski odcień.";
        Tangents = 14, "Styczne", "Kierunek, w którym leży tekstura.";
        Roughness = 15, "Szorstkość", "Czarne błyszczy, białe jest matowe.";
        Metal = 16, "Metal", "Białe jest metalem.";
        Uv = 17, "Szachownica UV", "Ułożenie tekstur na modelach.";
        TexelDensity = 18, "Gęstość tekstur", "Niebieskie: tekstura za duża. Zielone: w sam raz. Czerwone: rozmyta.";
        Depth = 19, "Głębia", "Im jaśniej, tym dalej.";
        Position = 20, "Pozycja w świecie", "Pasy co metr na osiach X, Y i Z.";
        Motion = 21, "Ruch", "Szare stoi, kolorowe porusza się na ekranie.";
        Cascades = 22, "Mapy cieni", "Czerwona, zielona i niebieska: z której mapy jest cień.";
        Lod = 23, "Poziomy szczegółów (LOD)", "Zielone pełny model, żółte średni, czerwone uproszczony.";
        Objects = 24, "Obiekty", "Każdy obiekt ma swój kolor.";
        Batches = 25, "Grupy rysowania", "Jeden kolor to jedno polecenie dla GPU.";
        Skinned = 26, "Animowane kośćmi", "Czerwone poruszają kości, szare są sztywne.";
        ShaderKind = 27, "Rodzaj shadera", "Zielone tani, niebieskie ziemia, czerwone drogi.";
        LightCount = 28, "Liczba lamp", "Ile lamp liczy każdy punkt.";
        Fog = 29, "Mgła", "Ile mgły leży przed powierzchnią.";
        Layers = 30, "Warstwy (overdraw)", "Ile powierzchni leży jedna za drugą.";
        Shaded = 31, "Malowanie po wielokroć", "Ile razy GPU naprawdę liczyło ten punkt.";
        Tint = 32, "Kolory bez tekstur", "Same barwy materiałów.";
        Ink = 33, "Kreska siatki", "Sama siatka na obrazie.";
    }
}

numbered! {
    /// What is done to the finished picture.
    Filter {
        None = 0, "Bez filtra", "";
        Raw = 1, "Surowe dane", "Bez krzywej kolorów: sam wynik shaderów.";
        Heat = 2, "Nakładanie", "Czarne nic, niebieskie raz, zielone kilka, czerwone wiele razy.";
        Brightness = 3, "Mapa jasności", "Od niebieskiego (ciemno) do czerwonego (bardzo jasno).";
        Clipped = 4, "Przepalenia", "Czerwone jest za jasne, niebieskie za ciemne.";
        Gray = 5, "Czarno-biały", "Czy widać kontrast bez kolorów.";
        Protan = 6, "Bez czerwieni (protanopia)", "Jak widzi osoba, która nie widzi czerwieni.";
        Deutan = 7, "Bez zieleni (deuteranopia)", "Jak widzi osoba, która nie widzi zieleni.";
        Tritan = 8, "Bez niebieskiego (tritanopia)", "Jak widzi osoba, która nie widzi niebieskiego.";
        Outlines = 9, "Krawędzie", "Miejsca, które mogą mieć schodki.";
        BloomOnly = 10, "Tylko poświata", "Sama poświata jasnych miejsc.";
        Negative = 11, "Negatyw", "Odwrócone kolory.";
    }
}

impl View {
    /// The numbers go to the screen as they are, not as light.
    pub fn is_raw(self) -> bool {
        !matches!(
            self,
            Self::Lit
                | Self::Lighting
                | Self::Sun
                | Self::Lamps
                | Self::Ambient
                | Self::Reflections
                | Self::Mirror
                | Self::Emission
        )
    }

    pub fn has_sky(self) -> bool {
        matches!(self, Self::Lit | Self::Unlit | Self::Lighting | Self::Mirror)
    }

    /// Everything drawn adds up.
    pub fn counts(self) -> bool {
        matches!(self, Self::Layers | Self::Shaded)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Wire {
    #[default]
    Off,
    /// Over the picture.
    Over,
    /// Nothing else is drawn.
    Only,
}

/// Parts of the scene that are left out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hidden {
    pub ground: bool,
    pub water: bool,
    pub sky: bool,
    pub models: bool,
    pub animated: bool,
    pub glass: bool,
    pub lines: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    pub view: View,
    pub filter: Filter,
    pub wire: Wire,
    pub hidden: Hidden,
    /// Enlarges the middle of the picture so many times. 0 and 1 leave it as it is.
    pub zoom: f32,
    /// What can be seen is decided for this camera instead of the one that looks.
    pub frozen: Option<CameraView>,
    /// Draws also what nobody sees.
    pub no_culling: bool,
    /// Every model in this detail: 0 is the finest.
    pub lod: Option<usize>,
    /// The far shadow maps are drawn in every frame, also on phones.
    pub all_shadow_maps: bool,
    pub no_shadows: bool,
    /// Towards the sun, in place of the level's.
    pub sun: Option<Vec3>,
    /// Its brightness, times that of the level. 0 stands for 1.
    pub sun_power: f32,
    /// Writes down what `Seen` holds.
    pub watch: bool,
}

/// A model of the frame, as a tester wants to see it.
#[derive(Clone, Debug)]
pub struct SeenModel {
    pub name: String,
    pub center: Vec3,
    pub radius: f32,
    pub lod: usize,
    pub in_view: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Seen {
    pub models: Vec<SeenModel>,
    /// From a bone to its child, in the world.
    pub bones: Vec<[Vec3; 2]>,
    /// Place, reach and whether it is a spot light.
    pub lamps: Vec<(Vec3, f32, bool)>,
    /// What every kind of pass draws.
    pub passes: Vec<Drawn>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drawn {
    pub name: &'static str,
    pub calls: usize,
    pub objects: usize,
    pub triangles: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shaders_and_the_menu_count_the_views_alike() {
        for (i, view) in View::ALL.iter().enumerate() {
            assert_eq!(*view as usize, i);
            assert!(!view.label().is_empty() && !view.hint().is_empty());
        }
        for (i, filter) in Filter::ALL.iter().enumerate() {
            assert_eq!(*filter as usize, i);
        }
        let models = include_str!("../../../assets/shaders/pbr.wgsl");
        for view in View::ALL.iter().skip(1) {
            let used = format!("VIEW == {}u", *view as u32);
            assert!(models.contains(&used), "nothing shows {view:?}");
        }
        let picture = include_str!("../../../assets/shaders/tonemap.wgsl");
        for filter in Filter::ALL.iter().skip(1) {
            let used = format!("filter_id == {}u", *filter as u32);
            assert!(picture.contains(&used), "nothing does {filter:?}");
        }
    }
}
