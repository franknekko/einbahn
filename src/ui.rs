//! Colours, icons and small building blocks of the interface.
use einbahn::lang::t;
use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2, WidgetInfo, Role, pos2, vec2};
use std::sync::Arc;

pub const BG: Color32 = Color32::from_rgb(0, 0, 0);
pub const ROW: Color32 = Color32::from_rgb(12, 12, 15);
pub const RAISED: Color32 = Color32::from_rgb(33, 32, 41);
pub const TEXT: Color32 = Color32::from_rgb(240, 240, 245);
pub const SOFT: Color32 = Color32::from_rgb(176, 175, 189);
/// Smallest labels, still 5:1 contrast on black.
pub const DIM: Color32 = Color32::from_rgb(136, 134, 152);
pub const BLUE: Color32 = Color32::from_rgb(86, 187, 236);
pub const GREEN: Color32 = Color32::from_rgb(88, 226, 148);
pub const RED: Color32 = Color32::from_rgb(255, 122, 116);
pub const VPN_OFF: Color32 = Color32::from_rgb(178, 30, 38);

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}
pub fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn setup(ctx: &egui::Context) {
    let mut f = FontDefinitions::default();
    f.font_data.insert("inter".into(), Arc::new(FontData::from_static(include_bytes!("../assets/Inter-Regular.ttf"))));
    f.font_data.insert("inter-bold".into(), Arc::new(FontData::from_static(include_bytes!("../assets/Inter-SemiBold.ttf"))));
    let rest = f.families[&FontFamily::Proportional].clone();
    let with = |n: &str| [vec![n.to_owned()], rest.clone()].concat();
    f.families.insert(FontFamily::Name("bold".into()), with("inter-bold"));
    f.families.insert(FontFamily::Proportional, with("inter"));
    ctx.set_fonts(f);

    ctx.set_theme(egui::Theme::Dark);
    ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(egui::SystemTheme::Dark));
    ctx.all_styles_mut(|s| {
        for (k, v) in &mut s.text_styles {
            *v = font(if *k == egui::TextStyle::Small { 12.0 } else { 14.0 });
        }
        s.spacing.button_padding = vec2(14.0, 8.0);
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.interaction.selectable_labels = false;
        let v = &mut s.visuals;
        v.override_text_color = None;
        v.panel_fill = BG;
        v.window_fill = ROW;
        v.extreme_bg_color = ROW;
        v.selection.bg_fill = Color32::from_rgb(30, 84, 112);
        v.selection.stroke = Stroke::new(1.5, BLUE);
        for (w, bg, fg) in [(&mut v.widgets.inactive, RAISED, SOFT), (&mut v.widgets.hovered, Color32::from_rgb(48, 47, 60), TEXT), (&mut v.widgets.active, Color32::from_rgb(60, 59, 74), TEXT)] {
            (w.weak_bg_fill, w.bg_fill) = (bg, bg);
            w.fg_stroke = Stroke::new(1.5, fg);
            w.bg_stroke = Stroke::NONE;
            w.corner_radius = CornerRadius::same(8);
            w.expansion = 0.0;
        }
        v.widgets.noninteractive.fg_stroke.color = TEXT;
    });
}

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Pause,
    Play,
    Check,
    Cross,
    Folder,
    Retry,
}

/// Draws an icon with uniform stroke width into a square with side length `s`.
pub fn icon(p: &egui::Painter, c: Pos2, s: f32, i: Icon, col: Color32) {
    let k = s / 16.0;
    let at = |x: f32, y: f32| c + vec2(x * k, y * k);
    let st = Stroke::new((1.6 * k).max(1.2), col);
    let path = |pts: &[(f32, f32)], closed: bool| {
        let pts: Vec<Pos2> = pts.iter().map(|(x, y)| at(*x, *y)).collect();
        p.add(if closed { Shape::closed_line(pts, st) } else { Shape::line(pts, st) });
    };
    match i {
        Icon::Pause => {
            path(&[(-3.0, -5.0), (-3.0, 5.0)], false);
            path(&[(3.0, -5.0), (3.0, 5.0)], false);
        }
        Icon::Play => path(&[(-3.5, -5.5), (5.5, 0.0), (-3.5, 5.5)], true),
        Icon::Check => path(&[(-5.5, 0.5), (-1.5, 4.5), (6.0, -4.5)], false),
        Icon::Cross => {
            path(&[(-4.5, -4.5), (4.5, 4.5)], false);
            path(&[(-4.5, 4.5), (4.5, -4.5)], false);
        }
        Icon::Folder => path(&[(-6.5, 5.0), (-6.5, -5.0), (-1.5, -5.0), (0.5, -2.5), (6.5, -2.5), (6.5, 5.0)], true),
        Icon::Retry => {
            let arc: Vec<(f32, f32)> = (0..=20).map(|n| (n as f32 / 20.0 * 5.0 - 0.6).sin_cos()).map(|(a, b)| (b * 5.5, a * 5.5)).collect();
            path(&arc, false);
            path(&[(1.6, -2.6), (4.6, -3.1), (5.4, -6.2)], false);
        }
    }
}

/// Icon button with a tooltip that also gives screen readers its name.
pub fn icon_button(ui: &mut Ui, i: Icon, name: &str) -> Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    let hot = r.hovered() || r.has_focus();
    if hot {
        ui.painter().rect_filled(rect, 8.0, RAISED);
    }
    if r.has_focus() {
        ui.painter().rect_stroke(rect, 8.0, Stroke::new(1.5, BLUE), egui::StrokeKind::Inside);
    }
    icon(ui.painter(), rect.center(), 14.0, i, if hot { TEXT } else { SOFT });
    r.on_hover_text(name).on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Checkbox.
pub fn tick(p: &egui::Painter, c: Pos2, on: bool, hot: bool) {
    let r = Rect::from_center_size(c, Vec2::splat(20.0));
    p.rect(r, 6.0, if on { BLUE } else { BG }, Stroke::new(1.5, if on { BLUE } else if hot { SOFT } else { DIM }), egui::StrokeKind::Inside);
    if on {
        icon(p, c, 13.0, Icon::Check, BG);
    }
}

/// A pane of dark glass: translucent, with a bright edge. `light` is its brightness.
pub fn pane(p: &egui::Painter, r: Rect, light: u8) {
    p.rect(r, 14.0, Color32::from_rgba_unmultiplied(8, 10, 24, 110), Stroke::NONE, egui::StrokeKind::Inside);
    p.rect(r, 14.0, Color32::from_white_alpha(light), Stroke::new(1.0, Color32::from_white_alpha(light + 18)), egui::StrokeKind::Inside);
}

/// Name of a country and its position in the flag image.
pub fn country(code: &str) -> Option<(&'static str, usize)> {
    include_str!("../assets/countries.txt").lines().enumerate().find_map(|(i, l)| {
        let (de, en) = l.strip_prefix(code)?.strip_prefix(' ')?.split_once('|')?;
        Some((t(de, en), i))
    })
}

pub fn load_flags(ctx: &egui::Context) -> egui::TextureHandle {
    let img = image::load_from_memory(include_bytes!("../assets/flags.png")).expect("flag image").to_rgb8();
    let size = [img.width() as usize, img.height() as usize];
    ctx.load_texture("flags", egui::ColorImage::from_rgb(size, img.as_raw()), egui::TextureOptions::LINEAR)
}

pub fn flag(p: &egui::Painter, atlas: &egui::TextureHandle, n: usize, rect: Rect) {
    let [w, h] = atlas.resolution().map(|v| v as f32);
    let (x, y) = ((n % 16) as f32 * 96.0, (n / 16) as f32 * 72.0);
    let uv = Rect::from_min_max(pos2((x + 1.0) / w, (y + 1.0) / h), pos2((x + 95.0) / w, (y + 71.0) / h));
    p.add(egui::epaint::RectShape::filled(rect, 4.0, Color32::WHITE).with_texture(atlas.id(), uv));
    p.rect_stroke(rect, 4.0, Stroke::new(1.0, Color32::from_white_alpha(110)), egui::StrokeKind::Inside);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flags_match_the_list() {
        assert_eq!(country("DE").unwrap().0, t("Deutschland", "Germany"));
        assert_eq!(country("US").unwrap().0, t("Vereinigte Staaten", "United States"));
        assert!(country("ZZ").is_none());
        let n = include_str!("../assets/countries.txt").lines().count();
        let img = image::load_from_memory(include_bytes!("../assets/flags.png")).unwrap();
        assert_eq!((img.width(), img.height()), (16 * 96, n.div_ceil(16) as u32 * 72));
    }
}
