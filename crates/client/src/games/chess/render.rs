//! Zeichnet Brett, Figuren und Markierungen aus den Körpern der Bühne.

use std::f32::consts::PI;

use lancenter_games::chess::{Chess, Color, LegalMove, Piece, PieceKind, SIZE, Square};
use macroquad::{color::Color as Tone, prelude::*};

use super::{
    layout::{self, FRAME, HALF, PORTRAIT, TOP},
    pieces::Set,
};
use crate::{
    scene::{
        Body, Layer, Paint, Ring, Shape, Stage, ease_in_out, overshoot,
        palette::{
            self, ACCENT_HOVER, BOARD, COAL, EBONY, EBONY_TRIM, GOOD, IVORY, IVORY_TRIM, SIDE_ONE,
            SQUARE_DARK, SQUARE_LIGHT, TABLE, TEXT,
        },
        pose,
    },
    ui::SURFACE,
};

// Maße in Einheiten der Welt, also in Feldern.

/// Markierungen liegen knapp über den Feldern, sonst flimmern beide ineinander.
const DECAL_LIFT: f32 = 0.012;
/// So hoch schwebt die gewählte Figur über ihrem Feld.
const LIFT: f32 = 0.24;
/// Geschlagene Figuren stehen verkleinert neben dem Brett.
const BOOTY_SCALE: f32 = 0.6;
const BOOTY_SPACING: f32 = 0.64;
/// Mehr Figuren stehen nicht hintereinander, danach beginnt die nächste Reihe.
const BOOTY_ROW: u8 = SIZE;
/// Anteil des Wegs, nach dem eine ziehende Figur die geschlagene trifft.
const IMPACT: f32 = 0.8;
/// Bei der Rochade startet der Turm, wenn der König schon unterwegs ist, und springt
/// in dieser Höhe über ihn hinweg.
const ROOK_DELAY: f32 = 0.2;
const ROOK_SECONDS: f32 = 0.42;
const ROOK_ARC: f32 = 1.6;
/// So weit ist der Springer aus dem Profil zum Betrachter hin gedreht.
const KNIGHT_TURN: f32 = 0.1;
/// Ton der beiden Felder des letzten Zugs.
const TRAIL: Tone = Tone::new(1.0, 0.86, 0.45, 1.0);
/// Winkel, in dem ein umgestürzter König auf Fuß und Krone liegt.
const LYING: f32 = 1.46;

/// Ein Zug, der gerade über das Brett läuft. Die Partie steht schon danach.
#[derive(Debug, Clone, Copy)]
pub(super) struct Travel {
    pub played: LegalMove,
    /// Wer gezogen hat.
    pub color: Color,
    pub since: f64,
    /// Ob die ziehende Figur schon aufgetroffen ist.
    pub landed: bool,
}

impl Travel {
    /// Länge des Wegs in Feldern.
    fn span(&self) -> f32 {
        let (from, to) = (self.played.from, self.played.to);
        let files = f32::from(from.file()) - f32::from(to.file());
        let ranks = f32::from(from.rank()) - f32::from(to.rank());
        files.hypot(ranks)
    }

    /// Dauer, bis die ziehende Figur steht.
    pub(super) fn seconds(&self) -> f32 {
        0.22 + 0.04 * self.span()
    }

    /// Dauer, bis alles steht.
    pub(super) fn total(&self) -> f32 {
        if self.played.is_castling() {
            self.seconds().max(ROOK_DELAY + ROOK_SECONDS)
        } else {
            self.seconds()
        }
    }

    fn progress(&self, time: f64) -> f32 {
        ((time - self.since) as f32 / self.seconds()).clamp(0.0, 1.0)
    }

    pub(super) fn has_hit(&self, time: f64) -> bool {
        self.progress(time) >= IMPACT
    }

    pub(super) fn is_over(&self, time: f64) -> bool {
        (time - self.since) as f32 >= self.total()
    }

    /// Wo die ziehende Figur gerade ist: Sie gleitet mit einem kleinen Hüpfer, der
    /// Springer springt, und wer schlägt, kommt von oben.
    fn mover(&self, time: f64, bottom: Color) -> Vec3 {
        let arc = match self.played.piece {
            PieceKind::Knight => 0.75,
            _ if self.played.is_capture() => 0.3 + 0.02 * self.span(),
            _ => 0.07 + 0.02 * self.span(),
        };
        glide(self.played.from, self.played.to, bottom, self.progress(time), arc)
    }

    /// Wo der Turm einer Rochade gerade ist, und sein Zielfeld.
    fn rook(&self, time: f64, bottom: Color) -> Option<(Square, Vec3)> {
        let (from, to) = self.played.rook?;
        let progress = ((time - self.since) as f32 - ROOK_DELAY) / ROOK_SECONDS;
        Some((to, glide(from, to, bottom, progress, ROOK_ARC)))
    }
}

fn glide(from: Square, to: Square, bottom: Color, progress: f32, arc: f32) -> Vec3 {
    let eased = ease_in_out(progress);
    let (from, to) = (layout::center(from, bottom), layout::center(to, bottom));
    from.lerp(to, eased) + Vec3::Y * arc * (PI * eased).sin()
}

/// Was in einem Bild zu sehen ist.
pub(super) struct Shot<'a> {
    pub game: &'a Chess,
    /// Farbe, die unten sitzt.
    pub bottom: Color,
    pub time: f64,
    /// Gewählte Figur, ihre Züge und wie weit sie angehoben ist, von 0 bis 1.
    pub selected: Option<Square>,
    pub targets: &'a [LegalMove],
    pub lift: f32,
    /// Fuß der gewählten Figur, solange die Maus sie trägt oder sie auf die Antwort
    /// auf ihren Zug wartet.
    pub held: Option<Vec3>,
    /// Ob die Felder der Figuren getönt sind, die ziehen können: wenn man am Zug ist
    /// und noch keine gewählt hat. Sonst sähe man einer Figur nicht an, dass sie feststeht.
    pub movable: bool,
    /// Feld unter dem Zeiger, wenn dort etwas zu tun ist.
    pub hovered: Option<Square>,
    /// Feld, auf dem die Tastatur steht.
    pub cursor: Option<Square>,
    pub travel: Option<&'a Travel>,
    /// Zuletzt geschlagene Figur und wie weit sie neben dem Brett schon erschienen
    /// ist, von 0 bis 1.
    pub fresh: Option<(Piece, f32)>,
    /// Farbe des Königs, der umgestürzt ist, und wie weit, von 0 bis 1.
    pub toppled: Option<(Color, f32)>,
    /// „Einfache Grafik“: ohne Lichthöfe.
    pub simple: bool,
}

/// Eine Figur, wie sie in einem Bild steht.
struct Figure {
    piece: Piece,
    foot: Vec3,
    /// Höhe des Untergrunds, auf den ihr Schatten fällt.
    ground: f32,
    scale: f32,
    /// Neigung zur Seite im Bogenmaß, nach rechts positiv.
    lean: f32,
}

/// Figur über einer Tafel der Oberfläche.
pub(super) struct Portrait {
    pub piece: Piece,
    /// Ihre Mitte auf der virtuellen Fläche.
    pub at: Vec2,
    /// Bildpunkte je Feld.
    pub size: f32,
}

pub(super) struct Scenery {
    set: Set,
    /// Der Sockel samt Rahmen, die dunkle Fuge um die Felder und die Felder je Ton.
    slab: Shape,
    joint: Shape,
    squares: [Shape; 2],
    /// Flacher Ring um eine Figur, die sich schlagen lässt.
    ring: Shape,
}

impl Default for Scenery {
    fn default() -> Self {
        let up = vec2(0.0, 1.0);
        let reach = 2.0 * (HALF + FRAME);
        // Die Felder liegen eine Spur höher als der Rahmen, wie eingelegt.
        let height = TOP - 0.02;
        let mut slab = Shape::default();
        let block = Shape::block(vec3(reach, height, reach), 0.06);
        slab.append(&block, Mat4::from_translation(Vec3::Y * height / 2.0));
        let mut joint = Shape::default();
        patch(&mut joint, vec3(0.0, TOP - 0.01, 0.0), HALF + 0.06);
        let mut squares = [Shape::default(), Shape::default()];
        for square in Square::all() {
            let tone = usize::from(square.is_dark());
            if let Some(shape) = squares.get_mut(tone) {
                patch(shape, layout::center(square, Color::White), 0.5);
            }
        }
        Self {
            set: Set::new(),
            slab,
            joint,
            squares,
            ring: Shape::lathe(&[Ring::new(0.36, 0.0, up), Ring::new(0.46, 0.0, up)], 28),
        }
    }
}

/// Waagerechtes Quadrat um `middle`, von oben sichtbar.
fn patch(shape: &mut Shape, middle: Vec3, half: f32) {
    let [a, b, c, d] = [(-1.0, -1.0), (-1.0, 1.0), (1.0, 1.0), (1.0, -1.0)]
        .map(|(x, z)| shape.point(middle + vec3(x * half, 0.0, z * half), Vec3::Y));
    shape.quad(a, b, c, d);
}

fn tones(color: Color) -> (Tone, Tone) {
    match color {
        Color::White => (IVORY, IVORY_TRIM),
        Color::Black => (EBONY, EBONY_TRIM),
    }
}

impl Scenery {
    /// Was der Strahl des Zeigers der Reihe nach trifft: zuerst die Figuren, die
    /// nächste vorn, zuletzt das Feld dahinter. Wer auf den Kopf einer Figur zeigt,
    /// meint sie und nicht das Feld, das sie verdeckt.
    pub(super) fn aimed(&self, ray: layout::Ray, game: &Chess, bottom: Color) -> Vec<Square> {
        let mut struck: Vec<_> = game
            .pieces()
            .filter_map(|(square, piece)| {
                let start = ray.on_board - layout::center(square, bottom);
                let height = self.set.model(piece.kind).struck(start.xz(), ray.per_height.xz())?;
                Some((square, height))
            })
            .collect();
        struck.sort_by(|(_, a), (_, b)| b.total_cmp(a));
        let behind = layout::square_at(ray.on_board, bottom);
        struck.into_iter().map(|(square, _)| square).chain(behind).collect()
    }

    /// Höhe über dem Fuß, in der die Maus eine Figur trägt.
    pub(super) fn grip(&self, kind: PieceKind) -> f32 {
        self.set.model(kind).height * 0.45
    }

    pub(super) fn draw(&self, stage: &mut Stage, shot: &Shot) {
        self.draw_board(stage);
        draw_marks(stage, shot);
        self.draw_pieces(stage, shot);
        self.draw_targets(stage, shot);
        self.draw_booty(stage, shot);
    }

    fn draw_board(&self, stage: &mut Stage) {
        let ground = |color| Paint { color, glow: 0.0, layer: Layer::Ground };
        stage.floor(Vec3::ZERO, Vec2::splat(60.0), TABLE);
        // Schatten nur rings um das Brett: Unter ihm lägen sie auch auf den Feldern,
        // denn Markierungen kennen keine Tiefe. Das Licht kommt von links vorn, also
        // fallen sie rechts und hinten breiter aus.
        let reach = HALF + FRAME;
        stage.shadow(vec3(reach + 0.25, 0.0, -0.3), vec2(0.95, reach + 0.9), 0.55);
        stage.shadow(vec3(0.3, 0.0, -reach - 0.2), vec2(reach + 0.9, 0.85), 0.45);
        stage.shadow(vec3(-reach, 0.0, 0.0), vec2(0.55, reach + 0.6), 0.36);
        stage.shadow(vec3(0.0, 0.0, reach), vec2(reach + 0.6, 0.55), 0.36);
        // Dieselbe Farbe wie die anderen Bretter: Alles gehört in dieselbe Schachtel.
        stage.shape(&self.slab, Mat4::IDENTITY, ground(palette::shade(BOARD, 0.86)));
        stage.shape(&self.joint, Mat4::IDENTITY, ground(palette::shade(COAL, 1.3)));
        for (shape, tone) in self.squares.iter().zip([SQUARE_LIGHT, SQUARE_DARK]) {
            stage.shape(shape, Mat4::IDENTITY, ground(tone));
        }
    }

    fn draw_pieces(&self, stage: &mut Stage, shot: &Shot) {
        let (game, bottom, time) = (shot.game, shot.bottom, shot.time);
        let rook = shot.travel.and_then(|travel| travel.rook(time, bottom));
        for (square, piece) in game.pieces() {
            let mut figure = Figure {
                piece,
                foot: layout::center(square, bottom),
                ground: TOP,
                scale: 1.0,
                lean: 0.0,
            };
            if let Some(travel) = shot.travel.filter(|travel| travel.played.to == square) {
                figure.foot = travel.mover(time, bottom);
                // Der Bauer wandelt sich erst um, wenn er angekommen ist.
                figure.piece.kind = travel.played.piece;
            } else if let Some((_, place)) = rook.filter(|&(to, _)| to == square) {
                figure.foot = place;
            } else if shot.selected == Some(square) {
                figure.foot = shot.held.unwrap_or(figure.foot + Vec3::Y * LIFT * shot.lift);
            } else if let Some((_, fallen)) = shot
                .toppled
                .filter(|&(color, _)| piece.kind == PieceKind::King && piece.color == color)
            {
                figure.lean = fallen * self.fall(game, square, bottom);
            }
            self.stand(stage, &figure, bottom);
        }
        // Die geschlagene Figur bleibt stehen, bis die ziehende sie trifft.
        if let Some(travel) = shot.travel.filter(|travel| !travel.landed)
            && let Some((square, kind)) = travel.played.captured
        {
            let figure = Figure {
                piece: Piece { color: travel.color.other(), kind },
                foot: layout::center(square, bottom),
                ground: TOP,
                scale: 1.0,
                lean: 0.0,
            };
            self.stand(stage, &figure, bottom);
        }
    }

    /// Wohin und wie weit ein König umstürzt: auf ein freies Feld neben sich ganz,
    /// sonst lehnt er sich nur an den Nachbarn.
    fn fall(&self, game: &Chess, square: Square, bottom: Color) -> f32 {
        let free = |right: i8| {
            layout::step(square, (right, 0), bottom).is_none_or(|next| game.piece(next).is_none())
        };
        let reach = self.set.model(PieceKind::King).radius;
        match (free(1), free(-1)) {
            (true, _) => LYING,
            (false, true) => -LYING,
            (false, false) => (1.0 - 2.0 * reach).atan2(1.0),
        }
    }

    fn stand(&self, stage: &mut Stage, figure: &Figure, bottom: Color) {
        let Piece { color, kind } = figure.piece;
        let model = self.set.model(kind);
        let radius = model.radius * figure.scale;
        // Je höher die Figur schwebt, desto weiter wandert ihr Schatten und verblasst.
        let above = (figure.foot.y - figure.ground).max(0.0);
        let lying = figure.lean.sin() * model.height * figure.scale / 2.0;
        let shadow = vec3(
            figure.foot.x + 0.05 + 0.2 * above + lying,
            figure.ground + DECAL_LIFT,
            figure.foot.z - 0.05 - 0.2 * above,
        );
        let reach = vec2(radius * 1.3 + lying.abs(), radius * 1.3);
        stage.shadow(shadow, reach, 0.46 / (1.0 + 1.5 * above));

        let turn = match kind {
            // Im Profil erkennt man das Pferd am besten: die eigenen blicken nach links,
            // die des Gegners nach rechts, alle ein wenig zum Betrachter gewandt.
            PieceKind::Knight if color == bottom => PI + KNIGHT_TURN,
            PieceKind::Knight => -KNIGHT_TURN,
            _ => 0.0,
        };
        // Gekippt wird um die Kante des Fußes.
        let edge = Vec3::X * radius * figure.lean.signum();
        let pose = Mat4::from_translation(figure.foot + edge)
            * Mat4::from_rotation_z(-figure.lean)
            * Mat4::from_translation(-edge)
            * Mat4::from_rotation_y(turn)
            * Mat4::from_scale(Vec3::splat(figure.scale));
        let (body, trim) = tones(color);
        stage.shape(&model.body, pose, body);
        stage.shape(&model.trim, pose, trim);
    }

    /// Wohin die gewählte Figur ziehen darf: ein Punkt auf freien Feldern, ein Ring
    /// um Figuren, die sie schlägt.
    fn draw_targets(&self, stage: &mut Stage, shot: &Shot) {
        for target in shot.targets {
            // Eine Umwandlung steht je Zielfeld viermal in der Liste.
            if target.promotion.is_some_and(|promotion| promotion.kind() != PieceKind::Queen) {
                continue;
            }
            let place = layout::center(target.to, shot.bottom) + Vec3::Y * 2.0 * DECAL_LIFT;
            if target.is_capture() {
                stage.shape(&self.ring, pose(place, Vec3::ONE), Paint::decal(SIDE_ONE, 0.9));
            } else {
                stage.body(Body::Disc, pose(place, Vec3::splat(0.3)), Paint::decal(GOOD, 0.85));
            }
        }
    }

    /// Geschlagene Figuren, aufgereiht neben dem Brett auf der Seite dessen, der sie
    /// geschlagen hat: Bauern in der ersten Reihe, alle anderen dahinter.
    fn draw_booty(&self, stage: &mut Stage, shot: &Shot) {
        for (color, side) in [(shot.bottom.other(), 1.0), (shot.bottom, -1.0)] {
            let (mut pawns, mut others) = (0u8, 0u8);
            let mut captured = shot.game.captured(color).peekable();
            while let Some(kind) = captured.next() {
                let count = if kind == PieceKind::Pawn { &mut pawns } else { &mut others };
                let (row, place) = (*count / BOOTY_ROW, *count % BOOTY_ROW);
                *count += 1;
                let row = f32::from(row) + if kind == PieceKind::Pawn { 0.0 } else { 1.0 };
                let piece = Piece { color, kind };
                // Die jüngste ihrer Art erscheint erst, wenn sie vom Brett ist.
                let newest = captured.peek() != Some(&kind);
                let grown = match shot.fresh {
                    Some((fresh, grown)) if fresh == piece && newest => overshoot(grown),
                    _ => 1.0,
                };
                let hidden = shot.travel.is_some_and(|travel| {
                    newest
                        && !travel.landed
                        && travel.color != color
                        && travel.played.captured.is_some_and(|(_, taken)| taken == kind)
                });
                if hidden || grown <= 0.0 {
                    continue;
                }
                let edge = HALF + FRAME;
                let foot = vec3(
                    edge + 0.46 + row * BOOTY_SPACING,
                    0.0,
                    edge - 0.34 - f32::from(place) * BOOTY_SPACING,
                ) * side;
                let figure =
                    Figure { piece, foot, ground: 0.0, scale: BOOTY_SCALE * grown, lean: 0.0 };
                self.stand(stage, &figure, shot.bottom);
            }
        }
    }

    /// Zeichnet einzelne Figuren über die Oberfläche, als eigene Szene nach der des
    /// Bretts.
    pub(super) fn portraits(&self, stage: &mut Stage, portraits: &[Portrait]) {
        /// Anteil des Abstands zur Kamera, in dem die Figuren stehen: deutlich vor
        /// allem, was die Szene des Bretts in die Tiefe geschrieben hat.
        const NEAR: f32 = 0.45;
        stage.begin(&PORTRAIT);
        let (sin, cos) = PORTRAIT.pitch.sin_cos();
        let towards_eye = vec3(0.0, sin, cos);
        let depth = PORTRAIT.distance * NEAR;
        let plane = PORTRAIT.target + towards_eye * (PORTRAIT.distance - depth);
        // So viele Bildpunkte misst dort eine Einheit der Welt.
        let unit = SURFACE.y / (2.0 * depth * (PORTRAIT.fov / 2.0).tan());
        for portrait in portraits {
            let Some(middle) = stage.pick_plane(portrait.at, plane, towards_eye) else { continue };
            let model = self.set.model(portrait.piece.kind);
            let scale = portrait.size / unit;
            let turn = if portrait.piece.kind == PieceKind::Knight { -KNIGHT_TURN } else { 0.0 };
            let foot = middle - Vec3::Y * model.height * scale / 2.0;
            let pose = Mat4::from_translation(foot)
                * Mat4::from_rotation_y(turn)
                * Mat4::from_scale(Vec3::splat(scale));
            let (body, trim) = tones(portrait.piece.color);
            stage.shape(&model.body, pose, body);
            stage.shape(&model.trim, pose, trim);
        }
        stage.end();
    }
}

/// Getönte Felder: der letzte Zug, die Auswahl, ein König im Schach und wo Zeiger
/// oder Tastatur gerade stehen.
fn draw_marks(stage: &mut Stage, shot: &Shot) {
    let place = |square| layout::center(square, shot.bottom) + Vec3::Y * DECAL_LIFT;
    let tint = |stage: &mut Stage, square, color, opacity| {
        stage.floor(place(square), Vec2::splat(0.5), Paint::decal(color, opacity));
    };
    if let Some(last) = shot.game.last_move() {
        tint(stage, last.from, TRAIL, 0.4);
        tint(stage, last.to, TRAIL, 0.55);
    }
    if shot.movable {
        // Je Figur ein Feld, auch wenn sie mehrere Züge hat.
        let mut seen = [false; 64];
        for square in shot.game.legal_moves().iter().map(|legal| legal.from) {
            if let Some(seen) = seen.get_mut(usize::from(u8::from(square)))
                && !std::mem::replace(seen, true)
            {
                tint(stage, square, GOOD, 0.3);
            }
        }
    }
    if let Some(square) = shot.selected {
        tint(stage, square, ACCENT_HOVER, 0.55);
    }
    if let Some(square) = shot.game.check() {
        tint(stage, square, SIDE_ONE, 0.75);
        if !shot.simple {
            stage.halo(place(square) + Vec3::Y * 0.45, 1.15, SIDE_ONE, 0.4);
        }
    }
    if let Some(square) = shot.hovered.filter(|&square| shot.selected != Some(square)) {
        tint(stage, square, TEXT, 0.22);
    }
    if let Some(square) = shot.cursor {
        // Ein Rahmen aus vier Leisten, damit das Feld darunter zu erkennen bleibt.
        const WIDTH: f32 = 0.07;
        let middle = place(square) + Vec3::Y * DECAL_LIFT;
        let paint = Paint::decal(TEXT, 0.95);
        for side in [-1.0, 1.0] {
            let offset = side * (0.5 - WIDTH / 2.0);
            stage.floor(middle + Vec3::X * offset, vec2(WIDTH / 2.0, 0.5), paint);
            stage.floor(middle + Vec3::Z * offset, vec2(0.5 - WIDTH, WIDTH / 2.0), paint);
        }
    }
}
