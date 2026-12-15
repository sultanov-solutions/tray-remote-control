//! Настоящее меню значка. Если состав пунктов не изменился, меняются только тексты, галочки и
//! доступность на месте - так открытое меню не закрывается и не мигает при каждом опросе. Меню
//! пересобирается целиком, только когда пункты появились или исчезли.

use crate::icon;
use crate::model::{Item, Kind};
use std::collections::HashMap;
use tray_icon::menu::{CheckMenuItem, IconMenuItem, IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};

enum Handle {
    Item(MenuItem),
    Icon(IconMenuItem),
    Check(CheckMenuItem),
    Sub(Submenu),
}

/// То, что уже показано в пункте: чтобы не трогать его без нужды.
#[derive(PartialEq, Clone)]
struct Shown {
    text: String,
    enabled: bool,
    checked: bool,
    dot: Option<(u8, u8, u8)>,
    pic: Option<Vec<u8>>,
}

#[derive(Default)]
pub struct View {
    handles: HashMap<String, Handle>,
    shown: HashMap<String, Shown>,
    shape: String,
    /// Картинки 16x16 RGBA пунктов-действий по id (значки сайтов).
    pics: HashMap<String, Vec<u8>>,
}

fn shape(items: &[Item], pics: &HashMap<String, Vec<u8>>, depth: usize, out: &mut String) {
    for it in items {
        let kind = match &it.kind {
            Kind::Info => 'i',
            Kind::Action => 'a',
            Kind::Check(_) => 'c',
            Kind::Separator => '-',
            Kind::Sub(_) => 's',
        };
        let mark = if matches!(it.kind, Kind::Action) && pics.contains_key(&it.id) {
            'p'
        } else if it.dot.is_some() {
            '*'
        } else {
            ' '
        };
        out.push_str(&format!("{depth}{kind}{mark}{}\n", it.id));
        if let Kind::Sub(sub) = &it.kind {
            shape(sub, pics, depth + 1, out);
        }
    }
}

fn shown(it: &Item, pic: Option<&Vec<u8>>) -> Shown {
    Shown { text: it.text.clone(), enabled: it.enabled, checked: matches!(it.kind, Kind::Check(true)), dot: it.dot.map(|c| (c.0, c.1, c.2)), pic: pic.cloned() }
}

fn pic_icon(px: &[u8], dot: Option<icon::Color>) -> Option<tray_icon::menu::Icon> {
    // своя картинка у пункта с состоянием (служба): точка состояния в углу картинки
    let px = match dot { Some(c) => icon::with_dot(px, c), None => px.to_vec() };
    tray_icon::menu::Icon::from_rgba(px, 16, 16).ok()
}

fn dot_icon(c: icon::Color) -> Option<tray_icon::menu::Icon> {
    let (px, w, h) = icon::dot_rgba(c);
    tray_icon::menu::Icon::from_rgba(px, w, h).ok()
}

impl View {
    /// Приводит меню в соответствие с `items`. Возвращает новое меню, если его пришлось пересобрать
    /// (тогда его нужно отдать значку), иначе `None`.
    pub fn apply(&mut self, items: &[Item], pics: HashMap<String, Vec<u8>>) -> Option<Menu> {
        self.pics = pics;
        let mut sh = String::new();
        shape(items, &self.pics, 0, &mut sh);
        if sh == self.shape {
            self.update(items);
            return None;
        }
        self.shape = sh;
        self.handles.clear();
        self.shown.clear();
        let menu = Menu::new();
        for it in items {
            if let Some(h) = self.create(it) {
                let _ = menu.append(as_item(&h));
                self.handles.insert(it.id.clone(), h);
            } else {
                let _ = menu.append(&PredefinedMenuItem::separator());
            }
        }
        Some(menu)
    }

    fn create(&mut self, it: &Item) -> Option<Handle> {
        let pic = self.pics.get(&it.id).filter(|_| matches!(it.kind, Kind::Action)).and_then(|p| pic_icon(p, it.dot));
        self.shown.insert(it.id.clone(), shown(it, self.pics.get(&it.id)));
        Some(match &it.kind {
            Kind::Separator => return None,
            Kind::Info => Handle::Item(MenuItem::with_id(it.id.as_str(), &it.text, false, None)),
            Kind::Check(on) => Handle::Check(CheckMenuItem::with_id(it.id.as_str(), &it.text, it.enabled, *on, None)),
            Kind::Action if self.pics.contains_key(&it.id) => Handle::Icon(IconMenuItem::with_id(it.id.as_str(), &it.text, it.enabled, pic, None)),
            Kind::Action => match it.dot {
                Some(c) => Handle::Icon(IconMenuItem::with_id(it.id.as_str(), &it.text, it.enabled, dot_icon(c), None)),
                None => Handle::Item(MenuItem::with_id(it.id.as_str(), &it.text, it.enabled, None)),
            },
            Kind::Sub(sub) => {
                let s = Submenu::with_id(it.id.as_str(), &it.text, it.enabled);
                if let Some(c) = it.dot {
                    s.set_icon(dot_icon(c));
                }
                for child in sub {
                    if let Some(h) = self.create(child) {
                        let _ = s.append(as_item(&h));
                        self.handles.insert(child.id.clone(), h);
                    } else {
                        let _ = s.append(&PredefinedMenuItem::separator());
                    }
                }
                Handle::Sub(s)
            }
        })
    }

    fn update(&mut self, items: &[Item]) {
        for it in items {
            if let Kind::Sub(sub) = &it.kind {
                self.update(sub);
            }
            let pic = self.pics.get(&it.id);
            let new = shown(it, pic);
            let Some(old) = self.shown.get(&it.id).cloned() else { continue };
            if old == new {
                continue;
            }
            if let Some(h) = self.handles.get(&it.id) {
                match h {
                    Handle::Item(x) => {
                        x.set_text(&new.text);
                        x.set_enabled(new.enabled);
                    }
                    Handle::Icon(x) => {
                        x.set_text(&new.text);
                        x.set_enabled(new.enabled);
                        if old.dot != new.dot || old.pic != new.pic {
                            x.set_icon(match pic {
                                Some(p) => pic_icon(p, it.dot),
                                None => it.dot.and_then(dot_icon),
                            });
                        }
                    }
                    Handle::Check(x) => {
                        x.set_text(&new.text);
                        x.set_enabled(new.enabled);
                        x.set_checked(new.checked);
                    }
                    Handle::Sub(x) => {
                        x.set_text(&new.text);
                        if old.dot != new.dot {
                            x.set_icon(it.dot.and_then(dot_icon));
                        }
                    }
                }
            }
            self.shown.insert(it.id.clone(), new);
        }
    }

    /// После щелчка система сама переключает галочку - возвращаем её в то состояние, которое знает программа.
    pub fn restore_check(&self, id: &str) {
        if let (Some(Handle::Check(x)), Some(s)) = (self.handles.get(id), self.shown.get(id)) {
            x.set_checked(s.checked);
        }
    }
}

fn as_item(h: &Handle) -> &dyn IsMenuItem {
    match h {
        Handle::Item(x) => x,
        Handle::Icon(x) => x,
        Handle::Check(x) => x,
        Handle::Sub(x) => x,
    }
}
