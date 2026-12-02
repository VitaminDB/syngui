use super::{ElementId, ElementTree};
use crate::core::{Color, Point, Rect, Size};
use crate::render::{Border, DisplayList};
use crate::widget::LayoutHint;

impl ElementTree {
    pub fn build_display_list(&self, root_id: ElementId, list: &mut DisplayList, clip: Rect) {
        let Some(idx) = self.elements.resolve(root_id) else {
            return;
        };
        if let Some(node) = self.elements.get_by_idx(idx) {
            let do_clip = node.element.clip_content();
            node.element.build_display_list(list, clip);

            let child_clip = if do_clip {
                let corner_radius = node.element.clip_corner_radius();
                if corner_radius == [0.0; 4] {
                    list.push_clip(node.element.bounds());
                } else {
                    list.push_clip_rounded(node.element.bounds(), corner_radius);
                }
                clip.intersection(&node.element.bounds())
                    .unwrap_or(Rect::zero())
            } else {
                clip
            };

            for &child_idx in &node.children_idx {
                self.build_display_list_recursive_by_idx(child_idx, list, child_clip, child_clip);
            }

            if do_clip {
                list.pop_clip();
            }

            node.element.post_build_display_list(list, clip);
        }
    }

    fn build_display_list_recursive_by_idx(
        &self,
        idx: u32,
        list: &mut DisplayList,
        clip: Rect,
        cull_clip: Rect,
    ) {
        crate::perf::incr(crate::perf::Counter::DlVisit);
        if let Some(node) = self.elements.get_by_idx(idx) {
            if !node.element.is_visible() {
                crate::perf::incr(crate::perf::Counter::DlInvisibleSkip);
                return;
            }

            let pushed_transform = node
                .element
                .mss()
                .and_then(|m| m.compute_active_transform(node.element.bounds()));
            // Отсечение детей считается в координатах раскладки, а MSS-transform
            // двигает поддерево на экране: окно отсечения переводим в локальные
            // координаты обратной матрицей. Иначе полка, вдвинутая в экран
            // через translate-y/-x, отсекается как «за пределами вьюпорта».
            let mut cull_clip = cull_clip;
            if let Some(t) = pushed_transform {
                list.push_transform(t);
                if let Some(inv) = t.inverse() {
                    cull_clip = inv.outer_transformed_rect(&cull_clip);
                }
            }
            // 3D-поворот / отражение: поддерево рисуется в слой, слой
            // выводится спроецированным четырёхугольником.
            let projected = node
                .element
                .mss()
                .and_then(|m| m.projected_layer_params(node.element.bounds()));
            if let Some((t3d, refl)) = &projected {
                list.push_projected_layer(node.element.bounds(), t3d.as_ref(), refl.as_ref());
            }
            // прозрачность из @keyframes у элементов, которые не рисуют её сами
            // (Text, Row, Button…): слой на всё поддерево
            let kf_opacity = super::tree_keyframe_opacity(&*node.element);
            if let Some(o) = kf_opacity {
                list.push_opacity(o);
            }

            let do_clip = node.element.clip_content();
            let hint = &node.hint_cache;
            let is_tooltip = matches!(hint, LayoutHint::Tooltip { .. });
            // Portal и плавающее окно рисуются в оверлее поверх всего: их
            // содержимое отсекается по собственным границам, а не по
            // обрезающим предкам. Иначе окно, объявленное в панели с
            // `clip`, теряло всё, что ниже её края (#61 volna).
            let is_portal = matches!(
                hint,
                LayoutHint::Portal { .. } | LayoutHint::FloatingWindow { .. }
            );
            // Элементу — прямоугольник в координатах его раскладки
            // (`cull_clip`: сдвинут на прокрутку предков), а не экранный
            // `clip`. Детей дерево отсекает по нему же; с экранным
            // MarkdownView в прокрученной ленте сравнивал свои блоки не с тем
            // окном и пропускал видимые — сообщения рисовались пустыми.
            if !is_tooltip {
                // MSS `text-stroke` (наследуется) — контур текста элемента.
                let stroke = node.element.text_stroke();
                let prev_stroke = stroke.map(|s| list.set_text_stroke(Some(s)));
                node.element.build_display_list(list, cull_clip);
                if let Some(prev) = prev_stroke {
                    list.set_text_stroke(prev);
                }
            }

            let child_clip = if do_clip {
                let corner_radius = node.element.clip_corner_radius();
                if corner_radius == [0.0; 4] {
                    list.push_clip(node.element.bounds());
                } else {
                    list.push_clip_rounded(node.element.bounds(), corner_radius);
                }
                clip.intersection(&node.element.bounds())
                    .unwrap_or(Rect::zero())
            } else {
                clip
            };

            let scroll = node.element.scroll_offset();
            let child_cull = if do_clip {
                let base = cull_clip
                    .intersection(&node.element.bounds())
                    .unwrap_or(Rect::zero());
                if scroll.x != 0.0 || scroll.y != 0.0 {
                    Rect::new(
                        Point::new(base.origin.x + scroll.x, base.origin.y + scroll.y),
                        base.size,
                    )
                } else {
                    base
                }
            } else if scroll.x != 0.0 || scroll.y != 0.0 {
                Rect::new(
                    Point::new(cull_clip.origin.x + scroll.x, cull_clip.origin.y + scroll.y),
                    cull_clip.size,
                )
            } else {
                cull_clip
            };
            // Масштабирующий элемент (PanZoom, ScaleBox): дети в своих
            // координатах, окно отсечения переводим так же, как события —
            // (p + scroll) / k.
            let k = node.element.event_scale();
            let child_cull = if (k - 1.0).abs() > f32::EPSILON && k > f32::EPSILON {
                Rect::new(
                    Point::new(child_cull.origin.x / k, child_cull.origin.y / k),
                    Size::new(child_cull.size.width / k, child_cull.size.height / k),
                )
            } else {
                child_cull
            };

            let is_stack = matches!(hint, LayoutHint::Stack { .. });
            let active_count = node.element.active_child_count();

            let mut visible_buf: Vec<usize> = Vec::new();
            let can_use_filter = !is_tooltip
                && !is_portal
                && !is_stack
                && child_cull.size.width > 0.0
                && child_cull.size.height > 0.0;
            let uses_filter = can_use_filter
                && node
                    .element
                    .visible_child_indices(child_cull, &mut visible_buf);

            if uses_filter {
                let visible_count = visible_buf.len();
                let children_total = node.children_idx.len();
                let effective = active_count.min(children_total);
                crate::perf::add(
                    crate::perf::Counter::DlCulled,
                    effective.saturating_sub(visible_count) as u64,
                );
                for &i in &visible_buf {
                    if i >= effective {
                        continue;
                    }
                    let Some(&child_idx) = node.children_idx.get(i) else {
                        continue;
                    };
                    self.build_display_list_recursive_by_idx(
                        child_idx, list, child_clip, child_cull,
                    );
                }
            } else {
                let mut child_i = 0usize;
                for &child_idx in node.children_idx.iter().take(active_count) {
                    let is_tooltip_content = is_tooltip && child_i >= 1;
                    if !is_tooltip_content
                        && !is_portal
                        && child_cull.size.width > 0.0
                        && child_cull.size.height > 0.0
                    {
                        if let Some(child_node) = self.elements.get_by_idx(child_idx) {
                            let can_overflow = !child_node.element.clip_content()
                                && (matches!(child_node.hint_cache, LayoutHint::Stack { .. } | LayoutHint::PanZoom)
                                    || matches!(child_node.element.element_type_name(), "Reactive" | "Canvas"));
                            let cb = child_node.element.bounds();
                            if !can_overflow
                                && cb.size.width > 0.0
                                && cb.size.height > 0.0
                                && !cb.intersects(&child_cull)
                            {
                                crate::perf::incr(crate::perf::Counter::DlCulled);
                                child_i += 1;
                                continue;
                            }
                        }
                    }
                    if is_stack && child_i > 0 {
                        list.push_z_barrier();
                    }
                    if child_i == 1 && is_tooltip {
                        node.element.build_display_list(list, cull_clip);
                    }
                    if is_tooltip_content {
                        if let Some(child_node) = self.elements.get_by_idx(child_idx) {
                            let content_clip = child_node.element.bounds();
                            self.build_display_list_recursive_by_idx(
                                child_idx,
                                list,
                                content_clip,
                                content_clip,
                            );
                        }
                    } else if is_portal {
                        if let Some(child_node) = self.elements.get_by_idx(child_idx) {
                            let content_clip = child_node.element.bounds();
                            self.build_display_list_recursive_by_idx(
                                child_idx,
                                list,
                                content_clip,
                                content_clip,
                            );
                        }
                    } else {
                        self.build_display_list_recursive_by_idx(
                            child_idx, list, child_clip, child_cull,
                        );
                    }
                    child_i += 1;
                }
            }

            if do_clip {
                list.pop_clip();
            }

            node.element.post_build_display_list(list, cull_clip);

            if kf_opacity.is_some() {
                list.pop_opacity();
            }

            if projected.is_some() {
                list.pop_effect_layer();
            }
            if pushed_transform.is_some() {
                list.pop_transform();
            }
        }
    }

    /// Призрак перетаскивания. Пока элемент-источник жив, это его живой
    /// снимок: поддерево `source_id` рисуется ещё раз со сдвигом к курсору и
    /// полупрозрачно — плитка, вкладка или карточка выглядят при переносе
    /// так же, как на своём месте. Если источник уже исчез из дерева (или
    /// у него нулевые границы) — текстовая пилюля с `label` (или payload).
    pub fn build_drag_overlay(&self, list: &mut DisplayList) {
        let drag = match &self.drag_state {
            Some(d) if d.data.ghost => d,
            _ => return,
        };
        // цель под курсором рисует своё превью броска
        if drag.accepting && crate::widgets::overlay::drop_area::HIDE_GHOST.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }

        list.begin_overlay_absolute();

        let ghost_origin = Point::new(
            drag.current_pos.x - drag.drag_offset.x,
            drag.current_pos.y - drag.drag_offset.y,
        );

        let source_id = ElementId(drag.data.source_id);
        let source_alive = self.elements.resolve(source_id).is_some()
            && drag.source_bounds.size.width > 0.0
            && drag.source_bounds.size.height > 0.0;

        if source_alive {
            let dx = ghost_origin.x - drag.source_bounds.origin.x;
            let dy = ghost_origin.y - drag.source_bounds.origin.y;
            list.push_opacity(0.85);
            list.push_transform(crate::core::Transform::translation(dx, dy));
            // Клип — границы источника в его собственных координатах:
            // трансформация сдвигает и команды, и клипы.
            self.build_display_list(source_id, list, drag.source_bounds);
            list.pop_transform();
            list.pop_opacity();
            if drag.accepting {
                accept_mark(list, Rect::new(ghost_origin, drag.source_bounds.size));
            }
            list.end_overlay();
            return;
        }

        let display_text = drag.data.label.as_deref().unwrap_or(&drag.data.payload);
        let font_size = 14.0_f32;

        let text_width = self
            .text_measure
            .as_ref()
            .map(|tm| tm.measure_text_width(display_text, font_size, display_text.chars().count()))
            .unwrap_or(display_text.len() as f32 * font_size * 0.6);
        let min_width = (text_width + 24.0).max(drag.source_bounds.size.width);
        let size = Size::new(min_width, drag.source_bounds.size.height.max(32.0));
        let ghost_rect = Rect::new(ghost_origin, size);

        let bg = Color::from_hex("#2B2D31");
        let border_color = Color::from_hex("#4B4F58");
        let text_color = Color::from_hex("#F2F3F5");
        let shadow_color = Color::new(0.0, 0.0, 0.0, 0.4);

        list.push_opacity(0.85);

        let shadow_rect = Rect::new(Point::new(ghost_origin.x + 2.0, ghost_origin.y + 2.0), size);
        list.push_rect(shadow_rect, shadow_color, [8.0; 4]);

        list.push_rect_bordered(
            ghost_rect,
            bg,
            [8.0; 4],
            Border {
                width: 1.0,
                color: border_color,
            },
        );

        let text_rect = Rect::new(
            Point::new(ghost_rect.origin.x + 12.0, ghost_rect.origin.y),
            Size::new(ghost_rect.size.width - 24.0, ghost_rect.size.height),
        );
        list.push_text(display_text, text_rect, text_color, font_size);

        list.pop_opacity();
        if drag.accepting {
            accept_mark(list, ghost_rect);
        }
        list.end_overlay();
    }
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::TestHarness;
    use crate::widgets::*;

    /// Окно внутри обрезающей панели высотой 50: текст окна ниже её края
    /// всё равно рисуется.
    #[test]
    fn floating_window_content_not_culled_by_clipping_ancestor() {
        let open = use_signal(true);
        let w = Column::new().child(
            DecoratedBox::new().class("panel").clip(true).child(
                FloatingWindow::new("Окно")
                    .is_open(open)
                    .size(Size::new(300.0, 400.0))
                    .child(move || {
                        Column::new()
                            .gap(200.0)
                            .child(Text::new("верх"))
                            .child(Text::new("НИЗ"))
                    }),
            ),
        );
        let mut h = TestHarness::new(Box::new(w));
        h.apply_mss(".panel { height: 50; width: 400; }");
        for _ in 0..3 {
            h.layout_loose(800.0, 800.0);
            h.rebuild();
        }
        h.layout_loose(800.0, 800.0);
        let dl = format!("{:?}", h.paint());
        assert!(dl.contains("верх"));
        assert!(
            dl.contains("НИЗ"),
            "содержимое окна ниже края панели отсечено"
        );
    }

    /// `rotate-y` в MSS: поддерево элемента уходит в слой, который
    /// выводится спроецированным четырёхугольником (уже, чем элемент).
    #[test]
    fn mss_rotate_y_wraps_subtree_in_projected_layer() {
        let w = Column::new().child(DecoratedBox::new().class("card").child(Text::new("лицо")));
        let mut h = TestHarness::new(Box::new(w));
        h.apply_mss(".card { width: 100; height: 60; rotate-y: 60deg; perspective: 0; }");
        h.layout_loose(400.0, 400.0);
        let dl = h.paint();
        let quads = dl
            .commands()
            .into_iter()
            .find_map(|c| match c {
                crate::render::DrawCommand::BeginEffectLayer {
                    effect: crate::render::Effect::Projected(q),
                    ..
                } => Some(q),
                _ => None,
            })
            .expect("слой проекции");
        let q = &quads[0];
        let x = |i: usize| q.pos[i][0] / q.pos[i][2];
        // 100 px + запас 25 px с каждой стороны, cos 60° = 0.5.
        assert!(((x(1) - x(0)) - 75.0).abs() < 0.5, "{:?}", q.pos);
        let text = format!("{:?}", dl);
        assert!(text.contains("лицо"));
    }

    /// `box-reflect` без 3D тоже даёт слой — с четырёхугольником отражения.
    #[test]
    fn mss_box_reflect_adds_reflection_quad() {
        let w = Column::new().child(DecoratedBox::new().class("icon"));
        let mut h = TestHarness::new(Box::new(w));
        h.apply_mss(".icon { width: 40; height: 40; box-reflect: below 2px 0.5; }");
        h.layout_loose(200.0, 200.0);
        let dl = h.paint();
        let n = dl
            .commands()
            .into_iter()
            .find_map(|c| match c {
                crate::render::DrawCommand::BeginEffectLayer {
                    effect: crate::render::Effect::Projected(q),
                    ..
                } => Some(q.len()),
                _ => None,
            })
            .expect("слой проекции");
        assert_eq!(n, 2);
    }
}

/// Призрак над целью, которая примет брошенное: акцентная рамка и значок «+».
fn accept_mark(list: &mut DisplayList, r: Rect) {
    let accent = Color::from_hex("#2DD4BF");
    let r = Rect::new(
        Point::new(r.origin.x - 3.0, r.origin.y - 3.0),
        Size::new(r.size.width + 6.0, r.size.height + 6.0),
    );
    list.push_rect_bordered(
        r,
        accent.with_alpha(0.10),
        [10.0; 4],
        Border::new(2.0, accent),
    );
    let d = 22.0;
    let c = Point::new(
        r.origin.x + r.size.width - d * 0.6,
        r.origin.y + r.size.height - d * 0.6,
    );
    list.push_rect(
        Rect::new(
            Point::new(c.x - d / 2.0 - 2.0, c.y - d / 2.0 - 2.0),
            Size::new(d + 4.0, d + 4.0),
        ),
        Color::from_hex("#1E2530"),
        [(d + 4.0) / 2.0; 4],
    );
    list.push_rect(
        Rect::new(Point::new(c.x - d / 2.0, c.y - d / 2.0), Size::new(d, d)),
        Color::from_hex("#22C55E"),
        [d / 2.0; 4],
    );
    list.push_rect(
        Rect::new(Point::new(c.x - 6.0, c.y - 1.25), Size::new(12.0, 2.5)),
        Color::WHITE,
        [1.25; 4],
    );
    list.push_rect(
        Rect::new(Point::new(c.x - 1.25, c.y - 6.0), Size::new(2.5, 12.0)),
        Color::WHITE,
        [1.25; 4],
    );
}
