//! Dessin egui hors écran (annotations, texte épinglé) sur une image, par le moteur logiciel.

use egui::{Painter, Pos2, Rect, vec2};
use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};

/// Dessine `f` par-dessus l'image RGBA (1 point = 1 pixel) ; les pixels non touchés sont gardés tels quels.
pub fn sur_image(rgba: Vec<u8>, w: u32, h: u32, f: impl Fn(&Painter)) -> Vec<u8> {
    let ctx = egui::Context::default();
    socle::theme::install_fonts_with(&ctx, socle::theme::FontOptions { bold: true, ..Default::default() });
    let mut rendu = EguiSoftwareRender::new(ColorFieldOrder::Rgba);
    let mut out = rgba.clone();
    let ecran = Rect::from_min_size(Pos2::ZERO, vec2(w as f32, h as f32));
    // les premières images chargent les polices ; la dernière, repartie de l'image d'origine, compte
    for _ in 0..3 {
        let raw = egui::RawInput { screen_rect: Some(ecran), ..Default::default() };
        let mut s = ctx.run_ui(raw, |ui| f(&ui.ctx().layer_painter(egui::LayerId::background())));
        let prims = ctx.tessellate(s.shapes, 1.0);
        out.copy_from_slice(&rgba);
        rendu.render(&mut BufferMutRef::new(bytemuck::cast_slice_mut(&mut out), w as usize, h as usize), &prims, &s.textures_delta, 1.0);
        s.textures_delta.clear();
    }
    out
}
