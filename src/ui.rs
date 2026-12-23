use super::*;
use crate::{
    editor::{FOOT, HEADER, MARGIN, TH},
    media::{clock, extension},
};
use windows_reactor::{
    ButtonStyle as Style, GridLength as L, HorizontalAlignment as H, VerticalAlignment as V,
};
type Ctx = ViewContext<Cropee>;
const SKY: Color = Color::rgb(98, 203, 255);
const BLACK: Color = Color::rgb(10, 12, 16);
const WHITE: Color = Color::rgb(255, 255, 255);
const SHADE: Color = Color::argb(170, 6, 9, 14);
fn text(s: impl AsRef<str>, n: f64) -> TextBlock {
    TextBlock::new()
        .text(s)
        .font_size(n)
        .vertical_alignment(V::Center)
}
fn mono(s: impl AsRef<str>, n: f64) -> TextBlock {
    text(s, n).font_family("Consolas")
}
fn row(gap: f64) -> StackPanel {
    StackPanel::new()
        .orientation(Orientation::Horizontal)
        .spacing(gap)
        .vertical_alignment(V::Center)
}
fn icon(g: &str, n: f64) -> FontIcon {
    FontIcon::new()
        .glyph(g)
        .font_size(n)
        .vertical_alignment(V::Center)
}
fn button(c: &Ctx, m: Msg, glyph: &str, title: &str, style: Style) -> Button {
    let b = Button::new()
        .style(style)
        .on_click(c.message(m))
        .vertical_alignment(V::Center);
    if title.is_empty() {
        b.width(38.)
            .height(34.)
            .padding(0.)
            .content(icon(glyph, 16.))
    } else {
        b.padding(Thickness::xy(14., 8.))
            .content(row(9.).children((icon(glyph, 15.), text(title, 14.))))
    }
}
fn rect(x: f64, y: f64, w: f64, h: f64, col: Color) -> Border {
    Border::new()
        .canvas_left(x)
        .canvas_top(y)
        .width(w.max(0.))
        .height(h.max(0.))
        .background(col)
}
fn pointer(c: &Ctx, zone: Zone, content: impl Into<View>) -> Border {
    Border::new()
        .background(Color::transparent())
        .capture_pointer_on_press(true)
        .focus_on_pointer_release(true)
        .on_pointer_pressed(c.callback(move |p: PointerEventInfo| {
            if p.is_left_button_pressed {
                Msg::Pointer(zone, 0, p.x, p.y)
            } else {
                Msg::Nothing
            }
        }))
        .on_pointer_moved(c.callback(move |p: PointerEventInfo| {
            if p.is_left_button_pressed {
                Msg::Pointer(zone, 1, p.x, p.y)
            } else {
                Msg::Nothing
            }
        }))
        .on_pointer_released(c.callback(move |p: PointerEventInfo| Msg::Pointer(zone, 2, p.x, p.y)))
        .content(content)
}
fn shortcut(e: KeyEventInfo) -> Option<Msg> {
    let shift = e.modifiers.contains(InputModifiers::SHIFT);
    if e.modifiers.contains(InputModifiers::CONTROL) {
        return match e.key.0 {
            0x4f => Some(Msg::Open),
            0x53 => Some(if shift { Msg::Copy } else { Msg::AskReplace }),
            _ => None,
        };
    }
    if e.modifiers.contains(InputModifiers::ALT) {
        return None;
    }
    Some(match e.key.0 {
        0x20 => Msg::Play,
        0x25 => Msg::Step(-1, shift),
        0x27 => Msg::Step(1, shift),
        0x49 => Msg::Mark(true),
        0x4f => Msg::Mark(false),
        0x24 => Msg::Jump(true),
        0x23 => Msg::Jump(false),
        0x4d => Msg::Mute,
        0x52 => Msg::Reset,
        0x43 => Msg::Crop,
        0x70 => Msg::Help,
        _ => return None,
    })
}

impl Cropee {
    fn home(&self, c: &Ctx) -> View {
        let center = StackPanel::new()
            .spacing(15.)
            .horizontal_alignment(H::Center)
            .vertical_alignment(V::Center)
            .children((
                Image::new()
                    .width(76.)
                    .height(76.)
                    .source_data(EncodedImage::from_static(include_bytes!(
                        "../assets/cropee.png"
                    )))
                    .horizontal_alignment(H::Center),
                text("Перетащите видео или аудио сюда", 25.)
                    .font_weight(FontWeight::SEMI_BOLD)
                    .horizontal_alignment(H::Center),
                text(
                    "Обрежьте видео, MP3 или WAV и сохраните нужный фрагмент",
                    14.,
                )
                .opacity(0.72)
                .horizontal_alignment(H::Center),
                button(c, Msg::Open, "\u{e8da}", "Открыть файл", Style::Accent)
                    .min_width(168.)
                    .margin(Thickness::xy(0., 7.))
                    .horizontal_alignment(H::Center),
            ));
        let tip = if self.menu {
            "Правая кнопка мыши по файлу  →  Cropee"
        } else {
            "Добавить Cropee в контекстное меню Проводника"
        };
        Grid::new()
            .children((
                center,
                Button::new()
                    .style(Style::Subtle)
                    .content(tip)
                    .on_click(c.message(Msg::Help))
                    .horizontal_alignment(H::Center)
                    .vertical_alignment(V::Bottom)
                    .margin(24.),
            ))
            .into()
    }
    fn stage(&self, c: &Ctx, e: &Editor) -> View {
        let (w, h) = e.stage_size(self.size);
        let mut layers: Vec<View> = Vec::new();
        if !e.audio() {
            layers.push(
                Image::new()
                    .width(w)
                    .height(h)
                    .stretch(Stretch::Fill)
                    .element_ref(&e.surface.target)
                    .into(),
            );
        } else if let Some(img) = &e.img {
            layers.push(
                Image::new()
                    .width(w)
                    .height(h)
                    .stretch(Stretch::Fill)
                    .source_data(img.clone())
                    .into(),
            );
        } else {
            layers.push(
                text("Загрузка…", 15.)
                    .foreground(WHITE)
                    .horizontal_alignment(H::Center)
                    .into(),
            );
        }
        let mut overlay: Vec<View> = Vec::new();
        if e.audio() {
            let [a, b, t] = [e.begin, e.end, e.pos].map(|x| x / e.v.duration * w);
            overlay.extend([
                View::from(rect(0., 0., a, h, SHADE)),
                rect(b, 0., w - b, h, SHADE).into(),
                rect(a, 0., 1.6, h, SKY).into(),
                rect(b - 1., 0., 1.6, h, SKY).into(),
                rect(t, 0., 1.6, h, WHITE).into(),
            ]);
            overlay.push(
                rect(
                    (t - 51.).clamp(0., (w - 102.).max(0.)),
                    -33.,
                    102.,
                    25.,
                    WHITE,
                )
                .corner_radius(4.)
                .content(
                    mono(clock(e.pos, true), 14.)
                        .foreground(BLACK)
                        .horizontal_alignment(H::Center),
                )
                .into(),
            );
        } else if e.cropping || e.crop != media::Crop::default() {
            let [l, t, r, b] = e.crop.0.map(f64::from);
            let (x, y, right, bot) = (l * w, t * h, r * w, b * h);
            let (cw, ch) = (right - x, bot - y);
            for el in [
                rect(0., 0., w, y, SHADE),
                rect(0., bot, w, h - bot, SHADE),
                rect(0., y, x, ch, SHADE),
                rect(right, y, w - right, ch, SHADE),
            ] {
                overlay.push(el.into())
            }
            if e.cropping {
                overlay.push(
                    rect(x, y, cw, ch, Color::transparent())
                        .border_brush(SKY)
                        .border_thickness(2.)
                        .into(),
                );
                let grid = Color::argb(110, 255, 255, 255);
                for f in [1. / 3., 2. / 3.] {
                    overlay.push(rect(x + f * cw, y, 1., ch, grid).into());
                    overlay.push(rect(x, y + f * ch, cw, 1., grid).into());
                }
                for a in [0., 0.5, 1.] {
                    for b in [0., 0.5, 1.] {
                        if a != 0.5 || b != 0.5 {
                            overlay.push(
                                rect(x + cw * a - 5., y + ch * b - 5., 10., 10., SKY)
                                    .corner_radius(2.)
                                    .into(),
                            );
                        }
                    }
                }
                let [_, _, px, py] = e.crop.pixels(e.v.w, e.v.h);
                overlay.push(
                    rect(x + cw / 2. - 55., y + ch / 2. - 16., 110., 32., SHADE)
                        .corner_radius(6.)
                        .content(
                            text(format!("{px} × {py}"), 14.)
                                .foreground(WHITE)
                                .horizontal_alignment(H::Center),
                        )
                        .into(),
                );
            }
        }
        layers.push(
            Canvas::new()
                .is_hit_test_visible(false)
                .children(overlay)
                .into(),
        );
        let mut hit = pointer(c, Zone::Stage, Grid::new().children(layers))
            .width(w)
            .height(h)
            .horizontal_alignment(H::Center)
            .vertical_alignment(V::Center);
        if e.cropping {
            hit = hit.on_double_tapped(c.message(Msg::ClearCrop));
        }
        let mut stage: Vec<View> = vec![hit.into()];
        if let Some(s) = e
            .error
            .as_deref()
            .or_else(|| self.notice.as_ref().map(|(_, s)| s.as_str()))
        {
            stage.push(
                Border::new()
                    .background(SHADE)
                    .corner_radius(6.)
                    .padding(Thickness::xy(17., 9.))
                    .horizontal_alignment(H::Center)
                    .vertical_alignment(V::Bottom)
                    .margin(16.)
                    .content(
                        text(s, 14.)
                            .foreground(WHITE)
                            .text_trimming(TextTrimming::CharacterEllipsis)
                            .max_width(self.size.width - 100.),
                    )
                    .into(),
            );
        }
        Grid::new().background(BLACK).children(stage).into()
    }
    fn transport(&self, c: &Ctx, e: &Editor) -> View {
        let audio = e.audio();
        let vol = if e.v.audio == 0 || e.muted {
            "\u{e74f}"
        } else {
            "\u{e767}"
        };
        let left = row(9.).horizontal_alignment(H::Left).children((
            button(c, Msg::Mute, vol, "", Style::Subtle)
                .is_enabled(e.v.audio > 0)
                .tooltip("Звук предпросмотра  ·  M"),
            mono(clock(e.pos, true), 16.),
            mono(format!("/  {}", clock(e.v.duration, true)), 14.).opacity(0.6),
        ));
        let center = row(8.).horizontal_alignment(H::Center).children((
            button(c, Msg::Step(-1, false), "\u{e892}", "", Style::Subtle).tooltip(if audio {
                "Назад на 10 мс"
            } else {
                "Предыдущий кадр"
            }),
            button(
                c,
                Msg::Play,
                if e.playing() { "\u{e769}" } else { "\u{e768}" },
                "",
                Style::Accent,
            )
            .width(50.)
            .height(38.)
            .tooltip("Воспроизведение и пауза  ·  Пробел"),
            button(c, Msg::Step(1, false), "\u{e893}", "", Style::Subtle).tooltip(if audio {
                "Вперёд на 10 мс"
            } else {
                "Следующий кадр"
            }),
        ));
        let mut actions: Vec<View> = Vec::new();
        if let Some(s) = &e.v.sound {
            actions.push(
                text(
                    format!("{}  ·  {} Гц", extension(&e.v.path).to_uppercase(), s.rate),
                    13.,
                )
                .opacity(0.7)
                .into(),
            );
        } else {
            if self.size.width > 920. {
                actions.push(
                    text(
                        format!("{} × {}   ·   {:.2} fps", e.v.w, e.v.h, e.v.fps),
                        13.,
                    )
                    .opacity(0.62)
                    .into(),
                );
            }
            actions.push(
                button(
                    c,
                    Msg::Crop,
                    if e.cropping { "\u{e73e}" } else { "\u{e7a8}" },
                    if e.cropping {
                        "Готово"
                    } else {
                        "Кадр"
                    },
                    if e.cropping {
                        Style::Accent
                    } else {
                        Style::Subtle
                    },
                )
                .tooltip("Кадрирование  ·  C"),
            );
        }
        actions.push(
            button(c, Msg::Reset, "\u{e7a7}", "", Style::Subtle)
                .tooltip("Сбросить изменения  ·  R"),
        );
        Grid::new()
            .margin(Thickness::xy(20., 0.))
            .children((
                left,
                center,
                row(8.).horizontal_alignment(H::Right).children(actions),
            ))
            .into()
    }
    fn timeline(&self, c: &Ctx, e: &Editor) -> View {
        let w = self.size.width - 2. * MARGIN;
        let [a, b, t] = [e.begin, e.end, e.pos].map(|p| 16. + w * p / e.v.duration);
        let mut items: Vec<View> = Vec::new();
        let y = 27.;
        let ticks = (w / 112.).floor() as usize;
        for i in 0..=ticks {
            let f = i as f64 / ticks as f64;
            let at = f * e.v.duration;
            let tick = if e.v.duration < 12. {
                format!("{at:.2}")
            } else {
                clock(at.round(), false)
            };
            items.push(
                mono(&tick, 12.)
                    .canvas_top(1.)
                    .canvas_left(16. + w * f - (tick.len() as f64 * 6.5) * f)
                    .opacity(0.65)
                    .into(),
            );
        }
        items.push(rect(16., y, w, TH, Color::rgb(30, 34, 39)).into());
        if let Some(image) = &e.strip_image {
            items.push(
                Image::new()
                    .source_data(image.clone())
                    .stretch(Stretch::Fill)
                    .canvas_top(y)
                    .canvas_left(16.)
                    .width(w)
                    .height(TH)
                    .into(),
            );
        }
        items.push(rect(16., y, a - 16., TH, SHADE).into());
        items.push(rect(b, y, w + 16. - b, TH, SHADE).into());
        for x in [a - 14., b - 2.] {
            items.push(
                rect(x, y - 2., 16., TH + 4., SKY)
                    .corner_radius(4.)
                    .content(
                        Border::new()
                            .width(3.)
                            .height(19.)
                            .background(BLACK)
                            .corner_radius(1.),
                    )
                    .into(),
            );
        }
        for yy in [y - 2., y + TH - 1.] {
            items.push(rect(a - 3., yy, b - a + 6., 3., SKY).into());
        }
        items.push(rect(t - 2., y - 6., 4., TH + 12., SHADE).into());
        items.push(rect(t - 1., y - 6., 2., TH + 12., WHITE).into());
        items.push(
            rect(t - 5., y - 8., 10., 7., WHITE)
                .corner_radius(2.)
                .into(),
        );
        pointer(
            c,
            Zone::Timeline,
            Canvas::new().is_hit_test_visible(false).children(items),
        )
        .margin(Thickness::xy(20., 0.))
        .into()
    }
    fn footer(&self, c: &Ctx, e: &Editor) -> View {
        let left = row(8.).horizontal_alignment(H::Left).children((
            Button::new()
                .on_click(c.message(Msg::Mark(true)))
                .content(row(7.).children((icon("\u{e892}", 12.), mono(clock(e.begin, true), 14.))))
                .tooltip("Задать начало по курсору  ·  I"),
            Button::new()
                .on_click(c.message(Msg::Mark(false)))
                .content(row(7.).children((icon("\u{e893}", 12.), mono(clock(e.end, true), 14.))))
                .tooltip("Задать конец по курсору  ·  O"),
            row(8.)
                .margin(Thickness::xy(6., 0.))
                .opacity(0.75)
                .children((
                    icon("\u{e823}", 14.),
                    mono(clock(e.end - e.begin, true), 14.),
                ))
                .tooltip("Длительность фрагмента"),
        ));
        let right = row(10.).horizontal_alignment(H::Right).children((
            button(c, Msg::AskReplace, "\u{e74e}", "С заменой", Style::Default)
                .tooltip("Сохранить вместо оригинала  ·  Ctrl+S"),
            button(c, Msg::Copy, "\u{e8c8}", "Сохранить копию", Style::Accent)
                .tooltip("Создать файл  ·  Ctrl+Shift+S"),
        ));
        Grid::new()
            .margin(Thickness::xy(22., 0.))
            .children((left, right))
            .into()
    }
    fn workspace(&self, c: &Ctx, e: &Editor) -> View {
        Grid::new()
            .rows([L::STAR, L::Pixel(FOOT)])
            .children((
                self.stage(c, e),
                Grid::new()
                    .grid_row(1)
                    .rows([L::Pixel(62.), L::Pixel(97.), L::STAR])
                    .children((
                        self.transport(c, e),
                        Border::new().grid_row(1).content(self.timeline(c, e)),
                        Border::new().grid_row(2).content(self.footer(c, e)),
                    )),
            ))
            .into()
    }
    fn popup(&self, c: &Ctx, d: &Dialog) -> ContentDialog {
        let dlg = ContentDialog::new()
            .is_open(true)
            .close_button_text("Закрыть")
            .on_closed(c.callback(Msg::CloseDialog));
        match d{
            Dialog::Error(msg)=>dlg.title("Cropee").content(text(msg,15.).text_wrapping(TextWrapping::Wrap).max_width(430.)),
            Dialog::Help=>dlg.title("Параметры").content(StackPanel::new().spacing(12.).children((
                CheckBox::new().is_checked(self.menu).content("Cropee в контекстном меню Проводника").on_click(c.message(Msg::Menu)),
                text("В Windows 11 используйте «Показать дополнительные параметры», если пункт скрыт.",13.).text_wrapping(TextWrapping::Wrap).opacity(0.7).max_width(380.),
                text("Горячие клавиши",17.).font_weight(FontWeight::SEMI_BOLD),
                text("Пробел       Воспроизведение и пауза\nI  /  O            Начало и конец фрагмента\n←  /  →         Один кадр или 10 мс для звука\nShift + ←     Назад на секунду\nShift + →     Вперёд на секунду\nC  /  M          Рамка кадра и звук\nR                  Сбросить изменения\nCtrl + O        Открыть файл\nCtrl + S         Сохранить с заменой\nCtrl + Shift + S   Сохранить копию",14.).line_height(23.)
            ))),
            Dialog::Replace=>{
                let e=self.editor.as_ref().unwrap();
                let mut desc=format!("Длительность фрагмента — {}. ",clock(e.end-e.begin,true));
                if !e.audio(){
                    let [_,_,w,h]=e.crop.pixels(e.v.w,e.v.h);
                    desc.push_str(&format!("Размер кадра — {w} × {h}. Видео будет перекодировано. "));
                    if e.v.extra||e.v.hdr{desc.push_str("Субтитры, дополнительные видеодорожки и HDR не сохраняются. ")}
                }else if extension(&e.v.path)=="mp3"{desc.push_str("MP3 будет перекодирован. ");}
                desc.push_str("Отменить замену нельзя.");
                dlg.title("Заменить исходный файл?").primary_button_text("Заменить").close_button_text("Отмена").default_button(ContentDialogButton::Close)
                    .content(StackPanel::new().spacing(10.).children((
                        text(e.v.path.file_name().unwrap_or_default().to_string_lossy(),15.).font_weight(FontWeight::SEMI_BOLD).text_trimming(TextTrimming::CharacterEllipsis),
                        text(desc,15.).text_wrapping(TextWrapping::Wrap).max_width(410.)
                    )))
            }
        }
    }
    pub fn layout(&self, c: &mut Ctx) -> View {
        c.window_visuals(
            WindowVisuals::new()
                .backdrop(SystemBackdrop::Mica)
                .client_size(1080., 730.)
                .constraints(WindowConstraints {
                    min_width: Some(810.),
                    min_height: Some(525.),
                    ..Default::default()
                }),
        );
        c.on_window_size(c.callback(Msg::Size));
        let name = self
            .editor
            .as_ref()
            .and_then(|e| e.v.path.file_name())
            .unwrap_or_default()
            .to_string_lossy();
        c.window_title(if name.is_empty() {
            "Cropee".into()
        } else {
            format!("Cropee — {name}")
        });
        let title = TitleBar::new()
            .title("Cropee")
            .subtitle(name)
            .preferred_height(WindowTitleBarHeight::Tall)
            .icon(Icon::image_data(EncodedImage::from_static(include_bytes!(
                "../assets/cropee.png"
            ))))
            .right_header(
                row(5.).children((
                    button(c, Msg::Open, "\u{e8da}", "Открыть", Style::Subtle)
                        .tooltip("Открыть файл  ·  Ctrl+O"),
                    button(c, Msg::Help, "\u{e712}", "", Style::Subtle)
                        .tooltip("Параметры и клавиши  ·  F1"),
                )),
            );
        let content = if let Some(e) = &self.editor {
            self.workspace(c, e)
        } else {
            self.home(c)
        };
        let mut views: Vec<View> = vec![
            title.into(),
            Border::new().grid_row(1).content(content).into(),
        ];
        if self.loading.is_some() || self.job.is_some() {
            let mut panel: Vec<View> = Vec::new();
            if let Some(j) = &self.job {
                let pct = j.progress.load(Acquire);
                panel.push(
                    text(format!("Сохранение   ·   {pct} %"), 17.)
                        .font_weight(FontWeight::SEMI_BOLD)
                        .into(),
                );
                panel.push(
                    ProgressBar::new()
                        .minimum(0.)
                        .maximum(100.)
                        .value(pct as f64)
                        .into(),
                );
                panel.push(
                    Button::new()
                        .content("Отменить")
                        .horizontal_alignment(H::Right)
                        .on_click(c.message(Msg::Cancel))
                        .into(),
                );
            } else {
                panel.push(text("Открываем файл…", 16.).into());
                panel.push(ProgressBar::new().is_indeterminate(true).into());
            }
            views.push(
                Border::new()
                    .grid_row(1)
                    .background(SHADE)
                    .content(
                        Border::new()
                            .background(ThemeBrush::SolidBackground)
                            .width(355.)
                            .corner_radius(10.)
                            .padding(24.)
                            .vertical_alignment(V::Center)
                            .horizontal_alignment(H::Center)
                            .content(StackPanel::new().spacing(18.).children(panel)),
                    )
                    .into(),
            );
        }
        let sender = c.sender();
        let root = Border::new()
            .is_tab_stop(true)
            .background(Color::transparent())
            .on_preview_key_down(RoutedCallback::new(move |key| {
                shortcut(key).is_some_and(|m| sender.send(m))
            }))
            .drop_policy(DragDropPolicy::new().storage_items(
                DragDropAction::new(DragDropOperation::Copy).caption("Открыть в Cropee"),
            ))
            .on_drop(c.callback(|data| match data {
                DroppedData::StorageItems(v) => Msg::File(v.first().map(|s| s.path.clone().into())),
                _ => Msg::Nothing,
            }))
            .content(
                Grid::new()
                    .rows([L::Pixel(HEADER), L::STAR])
                    .children(views),
            );
        if let Some(d) = &self.popup {
            root.content_dialog(self.popup(c, d))
        } else {
            root.into()
        }
    }
}
