//! Die Bühne: zeichnet Körper mit Licht aus einer festen Kamera so, dass Text und
//! Schaltflächen der Oberfläche passgenau darüber liegen. Die Kamera zeigt in der
//! virtuellen Fläche immer denselben Ausschnitt; ist das Fenster breiter oder höher,
//! setzt sich die Szene über deren Rand hinaus fort, statt dort hart zu enden.
//!
//! Sparsam genug für alte Rechner mit eingebauter Grafik: ein Licht, keine echten
//! Schatten, keine Nachbearbeitung, keine Texturen. Alle Ecken werden im Programm an
//! ihren Platz gerechnet und gesammelt; je Bild entstehen nur eine Handvoll
//! Zeichenaufrufe, auch bei Hunderten von Körpern.

use std::sync::LazyLock;

use macroquad::{
    miniquad::{
        BlendFactor, BlendState, BlendValue, Comparison, CullFace, Equation, PipelineParams,
        UniformDesc, UniformType,
    },
    prelude::*,
};

use super::{
    palette::{self, BACKGROUND, SHADOW},
    particles::{Burst, Particles},
    shapes::{Shape, normal_matrix},
};
use crate::ui::SURFACE;

/// Größe eines Zeichenaufrufs von macroquad, einzutragen beim Öffnen des Fensters.
/// Runde Körper brauchen rund sechs Einträge je Ecke, daher mehr als üblich.
pub(crate) const DRAW_CALL_VERTICES: usize = 10_000;
pub(crate) const DRAW_CALL_INDICES: usize = 48_000;
/// macroquad schneidet ab, was die Grenze erreicht.
const BATCH_VERTICES: usize = DRAW_CALL_VERTICES - 1;
const BATCH_INDICES: usize = DRAW_CALL_INDICES - 1;

/// Richtung zum Licht: von links oben und deutlich von vorn, damit auch stehende
/// Flächen leuchten. Weiche Schatten wirken am stimmigsten, wenn
/// sie ein wenig nach rechts hinten versetzt unter ihrem Körper liegen.
const LIGHT: Vec3 = vec3(-0.35, 0.55, 0.76);
/// Kantenbruch des Einheitswürfels.
const CUBE_BEVEL: f32 = 0.07;
/// Weitester Ausschlag der Kamera bei einer Erschütterung der Stärke 1.
const SHAKE_REACH: f32 = 0.35;
/// So schnell klingt eine Erschütterung ab, in Stärke je Sekunde.
const SHAKE_DECAY: f32 = 2.8;

const VERTEX: &str = "#version 100
attribute vec3 position;
attribute vec4 color0;
attribute vec4 normal;

varying lowp vec4 color;
varying mediump vec3 facing;
varying mediump vec3 place;
varying lowp float glow;

uniform mat4 Model;
uniform mat4 Projection;

void main() {
    gl_Position = Projection * Model * vec4(position, 1.0);
    color = color0 / 255.0;
    facing = normal.xyz;
    place = position;
    glow = normal.w;
}";

/// Ein Licht von oben, Himmelslicht von oben und Widerschein des Tischs von unten, ein
/// heller Saum an abgewandten Rändern und ein dunkler Fuß, wo etwas auf dem Tisch steht.
/// In der Ferne läuft alles in den Hintergrund aus.
const FRAGMENT: &str = "#version 100
precision mediump float;

varying lowp vec4 color;
varying mediump vec3 facing;
varying mediump vec3 place;
varying lowp float glow;

uniform vec4 Light;
uniform vec4 Eye;
uniform vec4 Fade;
uniform vec4 Backdrop;

vec3 shade() {
    vec3 n = normalize(facing);
    vec3 view = normalize(Eye.xyz - place);
    float sun = max(dot(n, Light.xyz), 0.0);
    vec3 sky = mix(vec3(0.27, 0.25, 0.29), vec3(0.41, 0.45, 0.57), n.y * 0.5 + 0.5);
    float rim = 1.0 - max(dot(n, view), 0.0);
    float gloss = max(dot(n, normalize(Light.xyz + view)), 0.0);
    gloss *= gloss; gloss *= gloss; gloss *= gloss; gloss *= gloss;
    float foot = (1.0 - abs(n.y)) * clamp(1.0 - place.y * 1.5, 0.0, 1.0);
    vec3 lit = color.rgb * (sky + vec3(0.90, 0.86, 0.78) * sun) * (1.0 - 0.32 * foot)
        + vec3(0.20) * gloss * gloss + sky * (0.30 * rim * rim * rim);
    return mix(lit, color.rgb, glow);
}

float haze() {
    float f = clamp((distance(place.xz, Fade.xy) - Fade.z) * Fade.w, 0.0, 1.0);
    return f * f * (3.0 - 2.0 * f);
}
";
const FRAGMENT_SOLID: &str = "
void main() {
    gl_FragColor = vec4(mix(shade(), Backdrop.rgb, haze()), 1.0);
}";
const FRAGMENT_BLEND: &str = "
void main() {
    gl_FragColor = vec4(shade(), color.a * (1.0 - haze()));
}";
const FRAGMENT_GLOW: &str = "
void main() {
    gl_FragColor = vec4(shade() * (color.a * (1.0 - haze())), 1.0);
}";

/// Feste Kamera eines Spiels. Sie blickt aus `distance` Entfernung auf `target`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct View {
    /// Dieser Punkt erscheint in der Mitte der Fläche.
    pub target: Vec3,
    pub distance: f32,
    /// Winkel über der Waagerechten im Bogenmaß: 0 blickt von der Seite, kurz vor
    /// einem Viertelkreis fast senkrecht von oben.
    pub pitch: f32,
    /// Drehung um die Hochachse im Bogenmaß; 0 blickt von vorn, also von +z.
    pub yaw: f32,
    /// Senkrechter Bildwinkel im Bogenmaß. Schmal (um 0,4) wirkt ruhig und fast wie
    /// eine Zeichnung, weit wirkt verzerrt.
    pub fov: f32,
    /// Abstand von `target` am Boden, ab dem alles in den Hintergrund ausläuft, und
    /// Abstand, ab dem nichts mehr zu sehen ist.
    pub fade: (f32, f32),
    /// Verschiebt das ganze Bild um so viele Punkte der virtuellen Fläche, ohne den
    /// Blickwinkel zu ändern. So steht ein Spiel neben statt unter den Tafeln der
    /// Oberfläche und bleibt trotzdem gerade vor der Kamera.
    pub shift: Vec2,
}

/// In welchem Durchgang etwas gezeichnet wird. Die Durchgänge folgen in dieser
/// Reihenfolge aufeinander.
///
/// miniquad kann die Tiefe nur prüfen, wenn es sie zugleich schreibt. Deshalb liegen
/// Schatten in einem eigenen Durchgang ganz ohne Tiefe direkt nach dem Untergrund, und
/// Durchscheinendes wird von hinten nach vorn gezeichnet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layer {
    /// Der Untergrund, auf dem alles steht: Tisch und Spielfeld. Undurchsichtig.
    Ground,
    /// Durchscheinendes flach auf dem Untergrund: Schatten und Markierungen. In der
    /// Reihenfolge der Aufrufe; alle Körper verdecken es, auch solche, die darunter lägen.
    Decal,
    /// Undurchsichtige Körper. Was vorn liegt, verdeckt, was hinten liegt.
    Solid,
    /// Durchscheinende Körper wie eine Vorschau, verdeckt von Undurchsichtigem davor.
    Ghost,
    /// Leuchtendes, das sich aufaddiert: Flammen, Funken, Lichthöfe. Verdeckt von
    /// Undurchsichtigem davor.
    Glow,
}

/// Womit ein Körper gezeichnet wird. Eine [`Color`] allein ergibt undurchsichtige Farbe.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Paint {
    /// Der Alphawert wirkt nur in durchscheinenden und leuchtenden Durchgängen.
    pub color: Color,
    /// Wie sehr die Farbe unabhängig vom Licht leuchtet: 0 gar nicht, 1 ganz.
    pub glow: f32,
    pub layer: Layer,
}

impl Paint {
    pub(crate) const fn solid(color: Color) -> Self {
        Self { color, glow: 0.0, layer: Layer::Solid }
    }

    /// Undurchsichtig und zum Anteil `glow` selbstleuchtend, etwa für Glut.
    pub(crate) const fn glowing(color: Color, glow: f32) -> Self {
        Self { color, glow, layer: Layer::Solid }
    }

    /// Flache, durchscheinende Farbe ohne Licht, für Markierungen auf dem Untergrund,
    /// etwa mit [`Stage::floor`].
    pub(crate) const fn decal(color: Color, opacity: f32) -> Self {
        Self { color: palette::with_alpha(color, opacity), glow: 1.0, layer: Layer::Decal }
    }

    /// Durchscheinender Körper mit Licht.
    pub(crate) const fn ghost(color: Color, opacity: f32) -> Self {
        Self { color: palette::with_alpha(color, opacity), glow: 0.0, layer: Layer::Ghost }
    }
}

impl From<Color> for Paint {
    fn from(color: Color) -> Self {
        Self::solid(color)
    }
}

/// Fertige Körper um den Ursprung für [`Stage::body`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Body {
    /// Würfel mit Kantenlänge 1 und gebrochenen Kanten.
    Cube,
    /// Kugel mit Durchmesser 1.
    Sphere,
    /// Stehender Zylinder mit Durchmesser 1 und Höhe 1.
    Cylinder,
    /// Stehende Kapsel mit Durchmesser 1 und Höhe 2, für Figuren.
    Capsule,
    /// Flache Scheibe mit Durchmesser 1 in der Ebene y = 0, nur von oben sichtbar.
    Disc,
}

struct Bodies {
    cube: Shape,
    sphere: Shape,
    cylinder: Shape,
    capsule: Shape,
    disc: Shape,
}

/// Lage eines Körpers ohne Drehung: Mittelpunkt und Maßstab je Achse. Für Drehungen
/// dient `Mat4::from_scale_rotation_translation`.
pub(crate) fn pose(position: Vec3, scale: Vec3) -> Mat4 {
    Mat4::from_scale_rotation_translation(scale, Quat::IDENTITY, position)
}

/// Genug Ecken, dass ein weicher Fleck rund wirkt; der verlaufende Rand verbirgt den Rest.
const SPOT_SEGMENTS: u16 = 16;
/// Dreiecke eines Flecks ohne und mit Kern, siehe [`Batch::spot`].
static SPOT_INDICES: LazyLock<(Vec<u16>, Vec<u16>)> = LazyLock::new(|| {
    let (mut plain, mut cored) = (Vec::new(), Vec::new());
    for segment in 0..SPOT_SEGMENTS {
        let next = (segment + 1) % SPOT_SEGMENTS;
        let (inner, outer) = (1, 1 + SPOT_SEGMENTS);
        plain.extend([0, inner + segment, inner + next]);
        cored.extend([0, inner + segment, inner + next]);
        cored.extend([inner + segment, outer + segment, outer + next]);
        cored.extend([inner + segment, outer + next, inner + next]);
    }
    (plain, cored)
});

/// Ecke, wie sie an die Grafikkarte geht.
struct Corner {
    position: Vec3,
    normal: Vec3,
    color: [u8; 4],
    glow: f32,
}

/// Gesammelte Dreiecke eines Durchgangs, aufgeteilt in Stücke, die je in einen
/// Zeichenaufruf passen. Die Stücke behalten ihren Speicher von Bild zu Bild.
#[derive(Default)]
struct Batch {
    meshes: Vec<Mesh>,
    used: usize,
    /// Was hineingelegt wurde, um es nach Entfernung ordnen zu können.
    items: Vec<Item>,
    /// Ob schon gemeldet wurde, dass ein Körper zu groß ist.
    refused: bool,
}

/// Ein Körper innerhalb eines Stücks.
struct Item {
    mesh: usize,
    /// Seine Einträge in der Liste der Dreiecke.
    indices: std::ops::Range<usize>,
    /// Entfernung von der Kamera.
    depth: f32,
}

impl Batch {
    fn clear(&mut self) {
        for mesh in &mut self.meshes {
            mesh.vertices.clear();
            mesh.indices.clear();
        }
        self.used = 0;
        self.items.clear();
    }

    /// `count` ist die Zahl der Ecken, die `corners` liefert, `depth` die Entfernung des
    /// Körpers von der Kamera.
    fn push(
        &mut self,
        depth: f32,
        count: usize,
        corners: impl Iterator<Item = Corner>,
        indices: &[u16],
    ) {
        if count > BATCH_VERTICES || indices.len() > BATCH_INDICES {
            if !std::mem::replace(&mut self.refused, true) {
                tracing::warn!(ecken = count, "Körper zu groß für einen Zeichenaufruf");
            }
            return;
        }
        let fits = |mesh: &Mesh| {
            mesh.vertices.len() + count <= BATCH_VERTICES
                && mesh.indices.len() + indices.len() <= BATCH_INDICES
        };
        if !self.used.checked_sub(1).and_then(|last| self.meshes.get(last)).is_some_and(fits) {
            if self.used == self.meshes.len() {
                self.meshes.push(Mesh { vertices: Vec::new(), indices: Vec::new(), texture: None });
            }
            self.used += 1;
        }
        let Some(mesh) = self.used.checked_sub(1).and_then(|last| self.meshes.get_mut(last)) else {
            return;
        };
        let base = mesh.vertices.len() as u16;
        let start = mesh.indices.len();
        self.items.push(Item { mesh: self.used - 1, indices: start..start + indices.len(), depth });
        mesh.vertices.extend(corners.map(|corner| Vertex {
            position: corner.position,
            uv: Vec2::ZERO,
            color: corner.color,
            normal: corner.normal.extend(corner.glow),
        }));
        mesh.indices.extend(indices.iter().map(|index| index + base));
    }

    fn shape(&mut self, depth: f32, shape: &Shape, pose: Mat4, paint: Paint) {
        let turn = normal_matrix(pose);
        let color: [u8; 4] = paint.color.into();
        let corners = shape.points().iter().map(|point| Corner {
            position: pose.transform_point3(point.position),
            normal: (turn * point.normal).normalize_or_zero(),
            color,
            glow: paint.glow,
        });
        self.push(depth, shape.points().len(), corners, shape.indices());
    }

    /// Runder Fleck, der zum Rand hin durchsichtig wird. `across` und `along` spannen
    /// ihn auf; sichtbar ist er von der Seite, auf die `across × along` zeigt. Bis zum
    /// Anteil `core` des Halbmessers behält er seine volle Stärke.
    fn spot(
        &mut self,
        depth: f32,
        center: Vec3,
        [across, along]: [Vec3; 2],
        color: Color,
        core: f32,
    ) {
        let normal = across.cross(along).normalize_or_zero();
        let solid: [u8; 4] = color.into();
        let clear: [u8; 4] = palette::with_alpha(color, 0.0).into();
        let corner = move |position, color| Corner { position, normal, color, glow: 1.0 };
        let rings: &[_] = if core > 0.0 { &[(core, solid), (1.0, clear)] } else { &[(1.0, clear)] };
        let around = rings.iter().flat_map(|&(reach, color)| {
            (0..SPOT_SEGMENTS).map(move |segment| {
                let angle = std::f32::consts::TAU * f32::from(segment) / f32::from(SPOT_SEGMENTS);
                let (sin, cos) = angle.sin_cos();
                corner(center + (across * cos + along * sin) * reach, color)
            })
        });
        let count = 1 + rings.len() * usize::from(SPOT_SEGMENTS);
        let indices = if core > 0.0 { &SPOT_INDICES.1 } else { &SPOT_INDICES.0 };
        self.push(depth, count, std::iter::once(corner(center, solid)).chain(around), indices);
    }

    /// Ordnet die Körper jedes Stücks von hinten nach vorn. So verdeckt Durchscheinendes
    /// nichts, was hinter ihm liegt, obwohl es die Tiefe schreibt.
    fn sort(&mut self, spare: &mut Vec<u16>) {
        self.items.sort_by(|a, b| a.mesh.cmp(&b.mesh).then(b.depth.total_cmp(&a.depth)));
        for (number, mesh) in self.meshes.iter_mut().take(self.used).enumerate() {
            spare.clear();
            for item in self.items.iter().filter(|item| item.mesh == number) {
                spare.extend_from_slice(mesh.indices.get(item.indices.clone()).unwrap_or_default());
            }
            std::mem::swap(&mut mesh.indices, spare);
        }
    }

    fn draw(&self) {
        self.meshes.iter().take(self.used).for_each(draw_mesh);
    }
}

#[derive(Default)]
struct Batches {
    ground: Batch,
    decal: Batch,
    solid: Batch,
    ghost: Batch,
    glow: Batch,
}

impl Batches {
    fn of(&mut self, layer: Layer) -> &mut Batch {
        match layer {
            Layer::Ground => &mut self.ground,
            Layer::Solid => &mut self.solid,
            Layer::Decal => &mut self.decal,
            Layer::Ghost => &mut self.ghost,
            Layer::Glow => &mut self.glow,
        }
    }
}

/// Kamera in der Form, die macroquad erwartet: die fertige Abbildung aufs ganze Fenster.
struct Lens(Mat4);

impl Camera for Lens {
    fn matrix(&self) -> Mat4 {
        self.0
    }

    fn depth_enabled(&self) -> bool {
        true
    }

    fn render_pass(&self) -> Option<macroquad::texture::RenderPass> {
        None
    }

    fn viewport(&self) -> Option<(i32, i32, i32, i32)> {
        None
    }
}

/// Zeichenfläche für Körper. Es gibt genau eine, erreichbar über `Ui::stage`.
///
/// Je Bild: [`Self::begin`], beliebig viele Körper, [`Self::end`]. Erst `end` zeichnet,
/// und zwar über alles, was die Oberfläche bis dahin gezeichnet hat; was sie danach
/// zeichnet, liegt über den Körpern. Teilchen und Erschütterungen laufen von selbst
/// weiter, und solange sie laufen, wird jedes Bild gezeichnet. Bewegt ein Spiel selbst
/// etwas, ruft es wie bisher `Ui::animate` auf.
pub(crate) struct Stage {
    solid: Material,
    decal: Material,
    ghost: Material,
    glow: Material,
    bodies: Bodies,
    batches: Batches,
    /// Zwischenspeicher beim Ordnen.
    spare: Vec<u16>,
    particles: Particles,
    /// Anteil des Fensters, den die virtuelle Fläche in Breite und Höhe einnimmt.
    fit: Vec2,
    /// Ort und Blickrichtung der Kamera.
    eye: Vec3,
    forward: Vec3,
    /// Welt nach virtueller Fläche und zurück, jeweils für die Kamera dieses Bildes.
    matrix: Mat4,
    inverse: Mat4,
    /// Richtungen nach rechts und oben aus Sicht der Kamera.
    right: Vec3,
    up: Vec3,
    fade: Vec4,
    /// Stärke der laufenden Erschütterung von 0 bis 1.
    trauma: f32,
    drawing: bool,
    /// Ob die Teilchen in diesem Bild schon gezeichnet sind.
    particles_drawn: bool,
}

impl Stage {
    /// Braucht ein geöffnetes Fenster. `simple` ist die Einstellung „Einfache Grafik“.
    pub(crate) fn new(simple: bool) -> Self {
        let alpha = BlendState::new(
            Equation::Add,
            BlendFactor::Value(BlendValue::SourceAlpha),
            BlendFactor::OneMinusValue(BlendValue::SourceAlpha),
        );
        let add = BlendState::new(Equation::Add, BlendFactor::One, BlendFactor::One);
        let mut stage = Self {
            solid: material(FRAGMENT_SOLID, None, true),
            decal: material(FRAGMENT_BLEND, Some(alpha), false),
            ghost: material(FRAGMENT_BLEND, Some(alpha), true),
            glow: material(FRAGMENT_GLOW, Some(add), true),
            bodies: Bodies {
                cube: Shape::block(Vec3::ONE, CUBE_BEVEL),
                sphere: Shape::sphere(0.5, 20),
                cylinder: Shape::cylinder(0.5, 1.0, 0.05, 24),
                capsule: Shape::capsule(0.5, 2.0, 16),
                disc: Shape::disc(0.5, 24),
            },
            batches: Batches::default(),
            spare: Vec::new(),
            particles: Particles::new(),
            fit: Vec2::ONE,
            eye: Vec3::Z,
            forward: Vec3::NEG_Z,
            matrix: Mat4::IDENTITY,
            inverse: Mat4::IDENTITY,
            right: Vec3::X,
            up: Vec3::Y,
            fade: Vec4::ZERO,
            trauma: 0.0,
            drawing: false,
            particles_drawn: false,
        };
        stage.set_simple(simple);
        stage
    }

    /// Mit „Einfache Grafik“ entstehen weniger Teilchen. Die Kantenglättung hängt
    /// dagegen am Fenster und ändert sich erst beim nächsten Start.
    pub(crate) fn set_simple(&mut self, simple: bool) {
        self.particles.sparse = simple;
    }

    /// Ob „Einfache Grafik“ gilt. Spiele sparen dann an eigenen Effekten.
    pub(crate) fn is_simple(&self) -> bool {
        self.particles.sparse
    }

    /// Einmal je Bild, auch wenn kein Spiel läuft: passt die Bühne an die virtuelle
    /// Fläche an, die mit dem Maßstab `scale` mittig im Fenster liegt, und lässt
    /// Teilchen und Erschütterung weiterlaufen.
    pub(crate) fn tick(&mut self, scale: f32, seconds: f32) {
        self.fit = SURFACE * scale / vec2(screen_width(), screen_height()).max(Vec2::ONE);
        // Nach einer Pause soll nichts einen Satz machen.
        let seconds = seconds.clamp(0.0, 0.05);
        self.particles.update(seconds);
        self.trauma = (self.trauma - SHAKE_DECAY * seconds).max(0.0);
        self.particles_drawn = false;
    }

    /// Ob sich von selbst noch etwas bewegt.
    pub(crate) fn is_busy(&self) -> bool {
        self.trauma > 0.0 || !self.particles.is_empty()
    }

    /// Beginnt eine Szene aus Sicht von `view`. Ab jetzt gelten [`Self::project`] und
    /// die Zeigerabfragen für dieses Bild. Ein Spiel darf je Bild mehrere Szenen
    /// nacheinander zeichnen, etwa um Körper über eine Tafel der Oberfläche zu legen.
    pub(crate) fn begin(&mut self, view: &View) {
        for layer in [Layer::Ground, Layer::Decal, Layer::Solid, Layer::Ghost, Layer::Glow] {
            self.batches.of(layer).clear();
        }
        // Genau senkrecht gäbe es kein Oben mehr.
        let pitch = view.pitch.clamp(-1.5, 1.5);
        let towards_eye =
            vec3(view.yaw.sin() * pitch.cos(), pitch.sin(), view.yaw.cos() * pitch.cos());
        self.forward = -towards_eye;
        self.right = Vec3::Y.cross(towards_eye).normalize();
        self.up = towards_eye.cross(self.right);
        let time = get_time() as f32;
        let shake = (self.right * (time * 53.0).sin() + self.up * (time * 67.0).cos())
            * (self.trauma * self.trauma * SHAKE_REACH);
        self.eye = view.target + towards_eye * view.distance + shake;
        let (near, far) = (view.distance * 0.2, view.distance * 4.0 + 50.0);
        // Nach der Abbildung verschoben: Das rückt das fertige Bild, nicht die Kamera.
        let shift = view.shift / SURFACE * vec2(2.0, -2.0);
        self.matrix = Mat4::from_translation(shift.extend(0.0))
            * Mat4::perspective_rh_gl(view.fov, SURFACE.x / SURFACE.y, near, far)
            * Mat4::look_at_rh(self.eye, view.target + shake, Vec3::Y);
        self.inverse = self.matrix.inverse();
        let (start, end) = view.fade;
        self.fade = vec4(view.target.x, view.target.z, start, 1.0 / (end - start).max(0.01));
        self.drawing = true;
    }

    /// Zeichnet die gesammelte Szene samt der Teilchen. Danach gilt wieder die
    /// gewöhnliche 2D-Ansicht der Oberfläche.
    pub(crate) fn end(&mut self) {
        if !std::mem::take(&mut self.drawing) {
            return;
        }
        if !std::mem::replace(&mut self.particles_drawn, true) {
            for sprite in self.particles.sprites() {
                let reach = sprite.size / 2.0;
                let layer = if sprite.glowing { Layer::Glow } else { Layer::Ghost };
                let axes = [self.right * reach, self.up * reach];
                let depth = sprite.position.dot(self.forward);
                self.batches.of(layer).spot(depth, sprite.position, axes, sprite.color, 0.0);
            }
        }
        self.batches.ghost.sort(&mut self.spare);
        self.batches.glow.sort(&mut self.spare);
        // Ein unsichtbarer Fleck nach dem Text, der schon wartet: Wächst die Schrifttextur nach
        // der Szene, während sie zuletzt benutzt wurde, bliebe wegen eines Fehlers in miniquad
        // (`delete_texture` vergisst die Bindung nicht) aller Text dauerhaft schwarz.
        draw_rectangle(-1.0, -1.0, 1.0, 1.0, BLANK);
        // Die virtuelle Fläche liegt mittig im Fenster; drumherum geht die Szene weiter.
        set_camera(&Lens(Mat4::from_scale(self.fit.extend(1.0)) * self.matrix));
        for material in [&self.solid, &self.decal, &self.ghost, &self.glow] {
            material.set_uniform("Light", LIGHT.normalize().extend(0.0));
            material.set_uniform("Eye", self.eye.extend(0.0));
            material.set_uniform("Fade", self.fade);
            material.set_uniform("Backdrop", BACKGROUND.to_vec());
        }
        gl_use_material(&self.solid);
        self.batches.ground.draw();
        gl_use_material(&self.decal);
        self.batches.decal.draw();
        gl_use_material(&self.solid);
        self.batches.solid.draw();
        gl_use_material(&self.ghost);
        self.batches.ghost.draw();
        gl_use_material(&self.glow);
        self.batches.glow.draw();
        gl_use_default_material();
        set_default_camera();
    }

    // ----- Körper -----

    /// Zeichnet einen eigenen Körper. Er darf höchstens knapp 10 000 Ecken haben;
    /// Größeres zerlegt das Spiel in mehrere Körper.
    pub(crate) fn shape(&mut self, shape: &Shape, pose: Mat4, paint: impl Into<Paint>) {
        let paint = paint.into();
        let depth = pose.w_axis.truncate().dot(self.forward);
        self.batches.of(paint.layer).shape(depth, shape, pose, paint);
    }

    /// Zeichnet einen der fertigen Körper. Ungleicher Maßstab staucht und streckt ihn,
    /// siehe [`squash`](super::squash).
    pub(crate) fn body(&mut self, body: Body, pose: Mat4, paint: impl Into<Paint>) {
        let paint = paint.into();
        let shape = match body {
            Body::Cube => &self.bodies.cube,
            Body::Sphere => &self.bodies.sphere,
            Body::Cylinder => &self.bodies.cylinder,
            Body::Capsule => &self.bodies.capsule,
            Body::Disc => &self.bodies.disc,
        };
        let depth = pose.w_axis.truncate().dot(self.forward);
        self.batches.of(paint.layer).shape(depth, shape, pose, paint);
    }

    /// Quader parallel zu den Achsen, dessen Kanten unabhängig von seiner Größe um
    /// `bevel` gebrochen sind. Das Arbeitspferd für Blöcke, Mauern und Leisten.
    pub(crate) fn block(&mut self, center: Vec3, size: Vec3, bevel: f32, paint: impl Into<Paint>) {
        let paint = paint.into();
        let color: [u8; 4] = paint.color.into();
        let half = size / 2.0;
        let inner = (half - Vec3::splat(bevel)).max(Vec3::ZERO);
        let cube = &self.bodies.cube;
        let corners = cube.points().iter().map(|point| {
            // Jede Ecke des Einheitswürfels liegt je Achse entweder ganz außen oder um
            // den Kantenbruch weiter innen.
            let outside = point.position.abs().cmpgt(Vec3::splat(0.5 - CUBE_BEVEL / 2.0));
            Corner {
                position: center + point.position.signum() * Vec3::select(outside, half, inner),
                normal: point.normal,
                color,
                glow: paint.glow,
            }
        });
        let depth = center.dot(self.forward);
        self.batches.of(paint.layer).push(depth, cube.points().len(), corners, cube.indices());
    }

    /// Ebene Fläche um `center`, die nach links und rechts sowie nach vorn und hinten
    /// je `half` weit reicht. Größer als der sichtbare Bereich gewählt, ist sie der
    /// Tisch: Ihre Ränder sieht man nicht, weil die Ferne in den Hintergrund ausläuft.
    /// Undurchsichtig gehört sie zum Untergrund, mit [`Paint::decal`] liegt sie als
    /// Markierung darauf.
    pub(crate) fn floor(&mut self, center: Vec3, half: Vec2, paint: impl Into<Paint>) {
        let paint = paint.into();
        let layer = if paint.layer == Layer::Solid { Layer::Ground } else { paint.layer };
        let depth = center.dot(self.forward);
        let color: [u8; 4] = paint.color.into();
        let corners = [(-1.0, -1.0), (-1.0, 1.0), (1.0, 1.0), (1.0, -1.0)].map(|(x, z)| Corner {
            position: center + vec3(x * half.x, 0.0, z * half.y),
            normal: Vec3::Y,
            color,
            glow: paint.glow,
        });
        self.batches.of(layer).push(depth, 4, corners.into_iter(), &[0, 1, 2, 0, 2, 3]);
    }

    /// Schachbrett aus `columns` × `rows` Feldern der Kantenlänge `cell` um `center`,
    /// abwechselnd in den beiden Tönen. Das Feld links hinten bekommt den ersten.
    pub(crate) fn checker(
        &mut self,
        center: Vec3,
        (columns, rows): (u16, u16),
        cell: f32,
        tones: [Color; 2],
    ) {
        let corner = center - vec3(f32::from(columns), 0.0, f32::from(rows)) * cell / 2.0;
        let [light, dark] = tones;
        for (column, row) in (0..columns).flat_map(|column| (0..rows).map(move |row| (column, row)))
        {
            let middle = corner + vec3(f32::from(column) + 0.5, 0.0, f32::from(row) + 0.5) * cell;
            let tone = if (column + row).is_multiple_of(2) { light } else { dark };
            self.floor(middle, Vec2::splat(cell / 2.0), tone);
        }
    }

    /// Weicher Schatten flach auf dem Untergrund in Höhe `center.y`. `reach` ist der
    /// Halbmesser nach links und rechts sowie nach vorn und hinten, `strength` die
    /// Deckkraft in der Mitte (um 0,4). Er ersetzt echte Schatten: ein Fleck unter
    /// jedem Körper genügt, damit er auf dem Tisch steht statt darüber zu schweben.
    /// Auf Körpern liegt er nicht, dafür gibt es [`Self::shadow_on_body`].
    pub(crate) fn shadow(&mut self, center: Vec3, reach: Vec2, strength: f32) {
        let axes = [Vec3::Z * reach.y, Vec3::X * reach.x];
        let color = palette::with_alpha(SHADOW, strength);
        self.batches.decal.spot(0.0, center, axes, color, 0.45);
    }

    /// Weicher Schatten auf der Oberseite eines Körpers, etwa einer Brücke. `axes` spannen ihn
    /// auf, die Fläche zeigt nach `axes[0]` × `axes[1]`. Er muss knapp über dem Körper liegen.
    pub(crate) fn shadow_on_body(&mut self, center: Vec3, axes: [Vec3; 2], strength: f32) {
        let color = palette::with_alpha(SHADOW, strength);
        self.batches.ghost.spot(center.dot(self.forward), center, axes, color, 0.45);
    }

    /// Lichthof, der sich stets der Kamera zuwendet und zum Rand hin verliert; für
    /// Flammen, Zündfunken und alles, was strahlen soll. `strength` um 0,5.
    pub(crate) fn halo(&mut self, center: Vec3, radius: f32, color: Color, strength: f32) {
        let axes = [self.right * radius, self.up * radius];
        let color = palette::with_alpha(color, strength);
        self.batches.glow.spot(center.dot(self.forward), center, axes, color, 0.0);
    }

    // ----- Bewegung -----

    /// Stößt Teilchen aus. Sie bewegen und zeichnen sich von selbst weiter.
    pub(crate) fn burst(&mut self, burst: &Burst) {
        self.particles.emit(burst);
    }

    /// Erschüttert die Kamera kurz. `strength` von 0 bis 1: 0,2 für einen Aufprall,
    /// 0,6 für eine Explosion in der Nähe. Mehrere zugleich addieren sich nicht.
    pub(crate) fn shake(&mut self, strength: f32) {
        self.trauma = self.trauma.max(strength.clamp(0.0, 1.0));
    }

    // ----- Zusammenspiel mit der Oberfläche -----

    /// Wo ein Punkt der Welt auf der virtuellen Fläche liegt, etwa für einen Namen
    /// über einer Figur. `None`, wenn er hinter der Kamera liegt.
    pub(crate) fn project(&self, world: Vec3) -> Option<Vec2> {
        let clip = self.matrix * world.extend(1.0);
        (clip.w > 0.0).then(|| (vec2(clip.x, -clip.y) / clip.w * 0.5 + Vec2::splat(0.5)) * SURFACE)
    }

    /// Rechteck der virtuellen Fläche, das ein flach auf dem Tisch liegendes Feld um den
    /// Ursprung mit den halben Maßen `half` einnimmt.
    pub(crate) fn field_area(&self, half: Vec2) -> Rect {
        let corners = [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)]
            .map(|(x, z)| self.project(vec3(x * half.x, 0.0, z * half.y)));
        let (mut low, mut high) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
        for point in corners.into_iter().flatten() {
            (low, high) = (low.min(point), high.max(point));
        }
        if low.x > high.x {
            return Rect::default();
        }
        Rect::new(low.x, low.y, high.x - low.x, high.y - low.y)
    }

    /// Wo der Zeiger (in Punkten der virtuellen Fläche, siehe `Ui::pointer`) den Tisch
    /// in Höhe y = 0 trifft.
    pub(crate) fn pick_ground(&self, pointer: Vec2) -> Option<Vec3> {
        self.pick_plane(pointer, Vec3::ZERO, Vec3::Y)
    }

    /// Wo der Zeiger die Ebene durch `origin` mit der Normalen `normal` trifft, etwa
    /// die Vorderseite eines stehenden Bretts. `None`, wenn er an ihr vorbeizeigt.
    pub(crate) fn pick_plane(&self, pointer: Vec2, origin: Vec3, normal: Vec3) -> Option<Vec3> {
        let screen = (pointer / SURFACE * 2.0 - Vec2::ONE) * vec2(1.0, -1.0);
        let near = self.inverse.project_point3(screen.extend(-1.0));
        let direction = self.inverse.project_point3(screen.extend(1.0)) - near;
        let slope = direction.dot(normal);
        let distance = (origin - near).dot(normal) / slope;
        (slope.abs() > 1e-6 && distance >= 0.0).then(|| near + direction * distance)
    }
}

/// `depth` gibt an, ob Körper davor verdecken; dann schreibt das Material auch selbst
/// die Tiefe, denn miniquad kennt nur beides zusammen.
fn material(main: &str, blend: Option<BlendState>, depth: bool) -> Material {
    let uniform = |name| UniformDesc::new(name, UniformType::Float4);
    let fragment = format!("{FRAGMENT}{main}");
    load_material(
        ShaderSource::Glsl { vertex: VERTEX, fragment: &fragment },
        MaterialParams {
            pipeline_params: PipelineParams {
                depth_test: Comparison::LessOrEqual,
                depth_write: depth,
                color_blend: blend,
                cull_face: CullFace::Back,
                ..Default::default()
            },
            uniforms: ["Light", "Eye", "Fade", "Backdrop"].map(uniform).into(),
            textures: Vec::new(),
        },
    )
    .expect("Die Grafikkarte nimmt das Zeichenprogramm für Körper nicht an")
}
