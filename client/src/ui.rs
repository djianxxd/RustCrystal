//! 原版 C#（1024x768）游戏界面布局：
//! `MainDialog` / `ChatDialog` / `ChatControlBar` / `BeltDialog` / `MiniMapDialog` /
//! `InventoryDialog` / `CharacterDialog`（人物/属性/状态/技能页）/ `BuffsDialog` /
//! `SkillBarDialog`（两栏技能栏）与装备/物品格。

use super::*;
use sdl3::render::{BlendMode, FRect};

const W: i32 = SCREEN_W as i32;
const H: i32 = SCREEN_H as i32;

/// `MainDialog` 底图 `Prguse/1` 为 1024x152，贴在屏幕底部。
const MAIN_Y: i32 = H - 152; // 616
const CHAT_X: i32 = 230;
const BELT_X: i32 = 230;
const MINIMAP_X: i32 = W - 126; // 898
const CHAR_X: i32 = W - 264; // 760
const CHAR_Y: i32 = 0;
/// `CharacterDialog` 页面容器（`CharacterPage`/`StatusPage`/`StatePage`/`SkillPage`）位置。
const CHAR_PAGE_X: i32 = CHAR_X + 8; // 768
const CHAR_PAGE_Y: i32 = CHAR_Y + 90; // 90
/// 聊天框底边固定（初始 y=671 + 高 68 = 739）。
const CHAT_BOTTOM_Y: i32 = H - 29; // 739

/// 原版 `OptionDialog`（Title/411，260x356）居中显示。
const OPTION_W: i32 = 260;
const OPTION_H: i32 = 356;
/// 原版 `MenuDialog`（Title/567，36x282）贴在主界面右侧（`W-36, MAIN_Y-282+15`）。
const MENU_W: i32 = 36;
const MENU_H: i32 = 282;

pub(crate) fn option_origin() -> (i32, i32) {
    ((W - OPTION_W) / 2, (H - OPTION_H) / 2)
}

pub(crate) fn menu_origin() -> (i32, i32) {
    (W - MENU_W, MAIN_Y - MENU_H + 15)
}

/// OptionDialog 各开关行 y（原版按钮 Location y）：SkillMode / SkillBar / Effect /
/// DropView / NameView / HPView / Observe / NewMove。
const OPTION_ROWS: [i32; 8] = [68, 93, 118, 143, 168, 193, 271, 296];

/// OptionDialog 某行状态按钮帧（原版 `OptionPanel_BeforeDraw`）：
/// 返回 (开启帧, 关闭帧, 开启按下帧, 关闭按下帧)。
pub(crate) fn option_row_frames(row: u8, value: bool) -> (usize, usize, usize, usize) {
    match row {
        0 => if value { (452, 453, 451, 454) } else { (450, 455, 451, 454) },
        5 => if value { (464, 465, 463, 466) } else { (462, 467, 463, 466) },
        7 => if value { (853, 848, 853, 850) } else { (851, 850, 853, 850) },
        _ => if value { (458, 459, 457, 460) } else { (456, 461, 457, 460) },
    }
}

/// 窗口缩放档位：(百分比, 文案, 相对 OptionDialog 左边 x)。
pub(crate) const SCALE_OPTIONS: [(u16, &str, i32); 4] = [
    (100, "100%", 140),
    (125, "125%", 170),
    (150, "150%", 200),
    (200, "200%", 230),
];

/// 14 个装备槽相对 `CharacterPage` 左上角的坐标（顺序同协议 `EquipmentSlot`）：
/// Weapon, Armour, Helmet, Torch, Necklace, BraceletL, BraceletR, RingL, RingR,
/// Amulet, Belt, Boots, Stone, Mount。
pub(crate) const EQUIP_SLOTS: [(i32, i32); 14] = [
    (123, 7),
    (163, 7),
    (203, 7),
    (203, 134),
    (203, 98),
    (8, 170),
    (203, 170),
    (8, 206),
    (203, 206),
    (8, 242),
    (88, 242),
    (48, 242),
    (128, 242),
    (203, 62),
];

/// 背包格 36x32，8 列 x 5 行（每页 40 格）：`x*36 + 9 + x`, `y%5*32 + 37 + y%5`。
pub(crate) fn inventory_cell_pos(x: i32, y: i32) -> (i32, i32) {
    (x * 36 + 9 + x, (y % 5) * 32 + 37 + (y % 5))
}

/// 背包页 → 第 `idx`（0..40）格对应的背包数组槽位（第一页 6..45，第二页 46..85）。
pub(crate) fn inventory_page_slot(page: usize, idx: usize) -> usize {
    if page == 0 { 6 + idx } else { 46 + idx }
}

/// 聊天框档位 0/1/2 对应的行数（原版 4 / 7 / 11）。
pub(crate) fn chat_line_count(size: usize) -> usize {
    match size {
        0 => 4,
        1 => 7,
        _ => 11,
    }
}

/// 聊天框档位 0/1/2 的背景帧号（Prguse 2221 / 2224 / 2227）与高度（68 / 116 / 164）。
pub(crate) fn chat_frame_index(size: usize) -> usize {
    2221 + size.min(2) * 3
}

pub(crate) fn chat_height(size: usize) -> i32 {
    68 + size.min(2) as i32 * 48
}

/// 聊天框顶边 y；切换档位时底边固定为 739（同 C# `ChangeSize`）。
pub(crate) fn chat_top_y(size: usize) -> i32 {
    CHAT_BOTTOM_Y - chat_height(size)
}

/// 聊天下方控制条（`ChatControlBar`）顶边 y（原版 `ChatDialog.Top - 15`，初始 656）。
pub(crate) fn chat_bar_y(size: usize) -> i32 {
    chat_top_y(size) - 15
}

/// 腰带栏（未翻转时）顶边 y（初始 618 = 656 - 38）。
pub(crate) fn belt_top_y(size: usize) -> i32 {
    chat_bar_y(size) - 38
}

/// 技能栏某槽位对应的绑定键值：栏 0 → 1..8（F1..F8），栏 1 → 9..16（Ctrl+F1..F8）。
pub(crate) fn skill_bar_key(bar: usize, slot: usize) -> u8 {
    (bar * 8 + slot + 1) as u8
}

/// 技能面板 `KeyLabel` 文本（同 C# `MagicButton.Update` 的 KeyLabel 格式）。
pub(crate) fn skill_key_text(key: u8) -> String {
    if key == 0 {
        return String::new();
    }
    const PREFIXES: [&str; 3] = ["", "CTRL", "Shift"];
    let prefix = PREFIXES[(((key - 1) / 8) as usize).min(2)];
    let newline = if key > 8 { "\n" } else { "" };
    format!("{prefix}{newline}F{}", (key - 1) % 8 + 1)
}

fn in_rect(x: i32, y: i32, rx: i32, ry: i32, rw: i32, rh: i32) -> bool {
    x >= rx && x < rx + rw && y >= ry && y < ry + rh
}

fn format_thousands(n: i64) -> String {
    let neg = n < 0;
    let digits = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if neg { format!("-{out}") } else { out }
}

/// 各聊天类型的（底色, 字色），与原版 `ChatDialog.ReceiveChat` 一致。
fn chat_style(kind: u8) -> (Color, Color) {
    match kind {
        1 => (Color::RGB(255, 255, 0), Color::BLACK),        // Shout
        2 => (Color::RGB(255, 0, 0), Color::WHITE),          // System
        3 => (Color::WHITE, Color::RGB(0, 100, 0)),          // Hint
        4 | 16 => (Color::BLUE, Color::WHITE),               // Announcement / LineMessage
        5 => (Color::WHITE, Color::RGB(165, 42, 42)),        // Group
        6 => (Color::WHITE, Color::RGB(0, 0, 139)),          // WhisperIn
        7 => (Color::WHITE, Color::RGB(100, 149, 237)),      // WhisperOut
        8 => (Color::WHITE, Color::GREEN),                   // Guild
        10 => (Color::RGB(225, 185, 250), Color::BLUE),      // LevelUp
        11 => (Color::RGB(139, 0, 0), Color::WHITE),         // System2
        12 => (Color::RGB(0, 0, 0), Color::RGB(255, 105, 180)), // Relationship (transparent bg)
        13 => (Color::WHITE, Color::RGB(128, 0, 128)),       // Mentor
        14 => (Color::RGB(0, 128, 0), Color::WHITE),         // Shout2
        15 => (Color::RGB(128, 0, 128), Color::WHITE),       // Shout3
        _ => (Color::WHITE, Color::BLACK),                   // Normal
    }
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let s: String = text.chars().take(max.saturating_sub(1)).collect();
        format!("{s}…")
    }
}

impl App {
    // -----------------------------------------------------------------------
    // 绘制辅助
    // -----------------------------------------------------------------------

    fn ui_mouse_in(&self, x: i32, y: i32, w: i32, h: i32) -> bool {
        in_rect(self.mouse.0 as i32, self.mouse.1 as i32, x, y, w, h)
    }

    fn ui_fill(&self, canvas: &mut Canvas<Window>, x: i32, y: i32, w: i32, h: i32, color: Color) {
        if w <= 0 || h <= 0 { return; }
        canvas.set_blend_mode(BlendMode::Blend);
        canvas.set_draw_color(color);
        let _ = canvas.fill_rect(Rect::new(x, y, w as u32, h as u32));
    }

    fn ui_stroke(&self, canvas: &mut Canvas<Window>, x: i32, y: i32, w: i32, h: i32, color: Color) {
        if w <= 0 || h <= 0 { return; }
        canvas.set_draw_color(color);
        let _ = canvas.draw_rect(Rect::new(x, y, w as u32, h as u32));
    }

    /// 按源矩形裁剪绘制图库帧（对应 C# `Library.Draw(index, section, location, ...)`）。
    fn draw_src(&mut self, canvas: &mut Canvas<Window>, lib: &str, index: usize,
                src: (i32, i32, i32, i32), dst: (i32, i32, i32, i32)) {
        if src.2 <= 0 || src.3 <= 0 || dst.2 <= 0 || dst.3 <= 0 {
            return;
        }
        let Some(tex) = self.gfx.image(lib, index) else { return };
        let _ = canvas.copy(
            tex.as_ref(),
            Some(FRect::new(src.0 as f32, src.1 as f32, src.2 as f32, src.3 as f32)),
            Some(FRect::new(dst.0 as f32, dst.1 as f32, dst.2 as f32, dst.3 as f32)),
        );
    }

    fn text_metrics(&mut self, text: &str, size: u16, color: Color) -> (i32, i32) {
        if text.is_empty() {
            return (0, 0);
        }
        match self.gfx.text(text, size, color) {
            Some((_, w, h)) => (w as i32, h as i32),
            None => (0, 0),
        }
    }

    fn draw_centered(&mut self, canvas: &mut Canvas<Window>, text: &str,
                     x: i32, y: i32, w: i32, h: i32, size: u16, color: Color) {
        if text.is_empty() { return; }
        if let Some((tex, tw, th)) = self.gfx.text(text, size, color) {
            let dx = x + (w - tw as i32) / 2;
            let dy = y + (h - th as i32) / 2;
            let _ = canvas.copy(tex.as_ref(), None, Rect::new(dx, dy, tw, th));
        }
    }

    fn draw_left_vcenter(&mut self, canvas: &mut Canvas<Window>, text: &str,
                         x: i32, y: i32, _w: i32, h: i32, size: u16, color: Color) {
        if text.is_empty() { return; }
        if let Some((tex, tw, th)) = self.gfx.text(text, size, color) {
            let dy = y + (h - th as i32) / 2;
            let _ = canvas.copy(tex.as_ref(), None, Rect::new(x, dy, tw, th));
        }
    }

    /// normal / hover / pressed 三态按钮（鼠标按下且悬停取 pressed，悬停取 hover）。
    fn draw_ui_button(&mut self, canvas: &mut Canvas<Window>, lib: &str,
                      normal: usize, hover: usize, pressed: usize,
                      x: i32, y: i32, w: i32, h: i32) {
        let hit = self.ui_mouse_in(x, y, w, h);
        let index = if hit && self.mouse_down { pressed } else if hit { hover } else { normal };
        self.draw_image(canvas, lib, index, x, y, false);
    }

    fn draw_two_state_button(&mut self, canvas: &mut Canvas<Window>, lib: &str,
                             normal: usize, pressed: usize, x: i32, y: i32, w: i32, h: i32) {
        let hit = self.ui_mouse_in(x, y, w, h);
        let index = if hit && self.mouse_down { pressed } else { normal };
        self.draw_image(canvas, lib, index, x, y, false);
    }

    fn push_hint(&mut self, text: &str) {
        // 原版客户端提示文字走 ChatType.Hint（白底深绿字）。
        self.game.push_chat(text.to_string(), 3);
        self.on_chat_message();
    }

    // -----------------------------------------------------------------------
    // 聊天过滤 / 配色 / 滚动
    // -----------------------------------------------------------------------

    fn chat_kind_at(&self, index: usize) -> u8 {
        self.game.chat_types.get(index).copied().unwrap_or(0)
    }

    /// 某条历史消息是否通过聊天设置里的过滤开关（`true` 表示隐藏该频道）。
    fn chat_line_visible(&self, index: usize) -> bool {
        match self.chat_kind_at(index) {
            0 | 16 => !self.chat_filters[0],
            6 | 7 => !self.chat_filters[1],
            1 | 14 | 15 => !self.chat_filters[2],
            2 | 11 => !self.chat_filters[3],
            12 => !self.chat_filters[4],
            13 => !self.chat_filters[5],
            5 => !self.chat_filters[6],
            8 => !self.chat_filters[7],
            _ => true,
        }
    }

    /// 过滤后的聊天历史（保持原顺序）。
    pub(crate) fn visible_chat_lines(&self) -> Vec<(String, u8)> {
        self.game.chat.iter().enumerate()
            .filter(|(i, _)| self.chat_line_visible(*i))
            .map(|(i, text)| (text.clone(), self.chat_kind_at(i)))
            .collect()
    }

    fn visible_chat_len(&self) -> usize {
        (0..self.game.chat.len()).filter(|i| self.chat_line_visible(*i)).count()
    }

    pub(crate) fn on_chat_message(&mut self) {
        let lines = chat_line_count(self.chat_size);
        let len = self.visible_chat_len();
        // 原本停在底部时，新消息到达自动跟随到底部。
        if self.chat_start + lines + 1 >= len {
            self.chat_start = len.saturating_sub(lines);
        }
    }

    pub(crate) fn scroll_chat(&mut self, delta: i32) {
        let lines = chat_line_count(self.chat_size);
        let len = self.visible_chat_len();
        let max_start = len.saturating_sub(lines);
        if delta > 0 {
            self.chat_start = self.chat_start.saturating_sub(delta as usize);
        } else if delta < 0 {
            self.chat_start = (self.chat_start + (-delta) as usize).min(max_start);
        } else {
            self.chat_start = self.chat_start.min(max_start);
        }
    }

    pub(crate) fn toggle_character_page(&mut self, page: u8) {
        if self.show_character && self.char_page == page {
            self.show_character = false;
        } else {
            self.show_character = true;
            self.char_page = page.min(3);
        }
    }

    /// 技能栏槽位施放：优先匹配 `magic.key == bar*8 + slot + 1`；
    /// 第一栏在角色还没有任何绑定键（旧存档）时退回按技能顺序取。
    pub(crate) fn cast_bar_slot(&mut self, bar: usize, slot: usize) {
        if self.screen != Screen::Game { return; }
        let key = skill_bar_key(bar, slot);
        let magic = self.game.magics.iter().find(|m| m.key == key).cloned()
            .or_else(|| {
                if bar == 0 && !self.game.magics.iter().any(|m| m.key > 0) {
                    self.game.magics.get(slot).cloned()
                } else {
                    None
                }
            });
        if let Some(magic) = magic {
            self.send(ClientMessage::Magic {
                spell: magic.spell,
                direction: self.game.direction,
                target_id: self.game.target.unwrap_or(0),
            });
        }
    }

    // -----------------------------------------------------------------------
    // 主界面（MainDialog）
    // -----------------------------------------------------------------------

    fn draw_main_dialog(&mut self, canvas: &mut Canvas<Window>) {
        let (mx, my) = (0, MAIN_Y);
        self.draw_image(canvas, "Prguse", 1, mx, my, false);

        let hp = self.game.hp;
        let mp = self.game.mp;
        let max_hp = self.game.max_hp.max(1);
        let max_mp = self.game.max_mp.max(1);
        let hp_only = self.game.class_id == 0 && self.game.level < 26;
        let orb_x = mx;
        let orb_y = my + 30;
        let hp_h = ((80 * hp.max(0)) as f32 / max_hp as f32).round() as i32;
        let hp_h = hp_h.clamp(0, 80);
        let orb_w = if hp_only { 100 } else { 50 };
        self.draw_src(canvas, "Prguse", if hp_only { 6 } else { 4 },
            (0, 80 - hp_h, orb_w, hp_h), (orb_x, orb_y + 80 - hp_h, orb_w, hp_h));
        if !hp_only {
            let mp_h = ((80 * mp.max(0)) as f32 / max_mp as f32).round() as i32;
            let mp_h = mp_h.clamp(0, 80);
            self.draw_src(canvas, "Prguse", 4,
                (51, 80 - mp_h, 50, mp_h), (orb_x + 51, orb_y + 80 - mp_h, 50, mp_h));
        }

        if self.hp_view {
            let hp_text = format!("HP {hp}/{max_hp}");
            let hp_w = self.text_metrics(&hp_text, 11, Color::WHITE).0;
            self.draw_text(canvas, &hp_text, orb_x + 50 - hp_w / 2, orb_y + 27 - 2, 11, Color::WHITE);
            if !hp_only {
                let mp_text = format!("MP {mp}/{max_mp} ");
                let mp_w = self.text_metrics(&mp_text, 11, Color::WHITE).0;
                self.draw_text(canvas, &mp_text, orb_x + 50 - mp_w / 2, orb_y + 42 - 2, 11, Color::WHITE);
            }
        } else {
            // 原版 Settings.HPView=false：TopLabel @(9,20) 两行、BottomLabel @(9,50)（相对 HealthOrb，
            // 即 MainDialog 的 y=50 / y=80），宽 85 居中。
            if hp_only {
                self.draw_centered(canvas, &format!("{hp}"), mx + 9, my + 50, 85, 12, 11, Color::WHITE);
                self.draw_centered(canvas, "--", mx + 9, my + 62, 85, 12, 11, Color::WHITE);
                self.draw_centered(canvas, &format!("{max_hp}"), mx + 9, my + 80, 85, 12, 11, Color::WHITE);
            } else {
                self.draw_centered(canvas, &format!(" {hp}    {mp} "), mx + 9, my + 50, 85, 12, 11, Color::WHITE);
                self.draw_centered(canvas, "---------------", mx + 9, my + 62, 85, 12, 11, Color::WHITE);
                self.draw_centered(canvas, &format!(" {max_hp}    {max_mp} "), mx + 9, my + 80, 85, 12, 11, Color::WHITE);
            }
        }

        // 等级 / 角色名
        self.draw_text(canvas, &self.game.level.to_string(), mx + 5, my + 108 - 2, 12, Color::WHITE);
        let name = self.game.name.clone();
        self.draw_centered(canvas, &name, mx + 6, my + 120, 90, 16, 12, Color::WHITE);

        // 经验条与百分比
        let (exp, max_exp) = self.game.stats.as_ref()
            .map(|s| (s.exp, s.max_experience))
            .unwrap_or((self.game.exp, 0));
        let exp_pct = if max_exp > 0 {
            (exp as f64 / max_exp as f64).clamp(0.0, 1.0)
        } else {
            0.0
        };
        if exp_pct > 0.0 {
            let ew = ((1004 - 3) as f64 * exp_pct) as i32;
            self.draw_src(canvas, "Prguse", 8, (0, 0, ew, 8), (mx + 9, my + 143, ew, 8));
        }
        let exp_text = format!("{:.2}%", exp_pct * 100.0);
        self.draw_centered(canvas, &exp_text, mx + 9, my + 133 - 2, 1004, 14, 11, Color::WHITE);

        // 金币 / 剩余负重 / 空格数 / 负重条
        let stats = self.game.stats.clone();
        let gold_text = format_thousands(self.game.gold as i64);
        self.draw_left_vcenter(canvas, &gold_text, mx + W - 105, my + 119, 99, 13, 11, Color::WHITE);
        let (bag_w, cur_w, free_slots) = stats.as_ref()
            .map(|s| (s.bag_weight, s.cur_bag_weight, s.free_slots))
            .unwrap_or((0, 0, self.game.inventory.len().min(u16::MAX as usize) as u16));
        let weight_text = (bag_w - cur_w).max(0).to_string();
        self.draw_left_vcenter(canvas, &weight_text, mx + W - 105, my + 101, 40, 14, 10, Color::WHITE);
        let space_text = free_slots.to_string();
        self.draw_left_vcenter(canvas, &space_text, mx + W - 30, my + 101, 26, 14, 10, Color::WHITE);
        if bag_w > 0 && cur_w > 0 {
            let pct = (cur_w as f32 / bag_w as f32).clamp(0.0, 1.0);
            let (lib, idx) = if pct <= 0.50 {
                ("Prguse", 76)
            } else if pct <= 0.75 {
                ("UI_32bit", 473)
            } else {
                ("UI_32bit", 472)
            };
            let bw = ((76 - 2) as f32 * pct) as i32;
            self.draw_src(canvas, lib, idx, (0, 0, bw, 12), (mx + W - 105, my + 103, bw, 12));
        }

        // 功能按钮
        let b = |dx: i32| mx + W - dx;
        self.draw_ui_button(canvas, "Prguse", 1903, 1904, 1905, b(96), my + 76, 20, 20);
        self.draw_ui_button(canvas, "Prguse", 1900, 1901, 1902, b(119), my + 76, 20, 20);
        self.draw_ui_button(canvas, "Prguse", 1906, 1907, 1908, b(73), my + 76, 20, 20);
        self.draw_ui_button(canvas, "Prguse", 1909, 1910, 1911, b(50), my + 76, 20, 20);
        self.draw_ui_button(canvas, "Prguse", 1912, 1913, 1914, b(27), my + 76, 20, 20);
        self.draw_ui_button(canvas, "Prguse", 1960, 1961, 1962, b(55), my + 35, 38, 38);
        self.draw_ui_button(canvas, "Prguse", 826, 827, 828, b(105), my + 35, 40, 38);
        self.draw_ui_button(canvas, "Prguse", 2164, 2165, 2166, b(160), my + 65, 20, 20);
        self.draw_ui_button(canvas, "Prguse", 2167, 2168, 2169, b(160), my + 90, 20, 20);
    }

    // -----------------------------------------------------------------------
    // 聊天框（ChatDialog）
    // -----------------------------------------------------------------------

    fn draw_chat_dialog(&mut self, canvas: &mut Canvas<Window>) {
        let size = self.chat_size.min(2);
        let top = chat_top_y(size);
        self.draw_image(canvas, "Prguse", chat_frame_index(size), CHAT_X, top, false);
        if self.transparent_chat {
            // 原版聊天设置“透明”页：聊天框整体半透明。
            self.ui_fill(canvas, CHAT_X, top, 632, chat_height(size), Color::RGBA(0, 0, 0, 90));
        }

        let line_count = chat_line_count(size);
        let all = self.visible_chat_lines();
        let len = all.len();
        let max_start = len.saturating_sub(line_count);
        if self.chat_start > max_start {
            self.chat_start = max_start;
        }
        let start = self.chat_start;
        let lines: Vec<(String, u8)> = all.into_iter().skip(start).take(line_count).collect();
        for (i, (line, kind)) in lines.iter().enumerate() {
            let text = truncate_chars(line, 92);
            let (back, fore) = chat_style(*kind);
            let ly = top + 1 + i as i32 * 13;
            if back.a > 0 {
                let (tw, th) = self.text_metrics(&text, 11, fore);
                self.ui_fill(canvas, CHAT_X + 1, ly, tw.max(1), th.max(1),
                    Color::RGBA(back.r, back.g, back.b, 255));
            }
            self.draw_text(canvas, &text, CHAT_X + 1, ly, 11, fore);
        }

        // 输入框（只在获得焦点时显示，同原版 ChatTextBox）
        if self.focus == InputFocus::Chat {
            let ix = CHAT_X + 1;
            let iy = top + 54 + size as i32 * 48;
            self.ui_fill(canvas, ix, iy, 627, 13, Color::RGB(105, 105, 105));
            let text = self.chat_input.clone();
            if !text.is_empty() {
                self.draw_text(canvas, &text, ix + 2, iy - 2, 11, Color::BLACK);
            }
        }

        // 滚动按钮：Home / Up / Down / End
        let sx = CHAT_X + 618;
        self.draw_ui_button(canvas, "Prguse", 2018, 2019, 2020, sx, top + 1, 12, 8);
        self.draw_ui_button(canvas, "Prguse", 2021, 2022, 2023, sx, top + 9, 12, 6);
        self.draw_ui_button(canvas, "Prguse", 2024, 2025, 2026, sx, top + 39 + size as i32 * 48, 12, 6);
        self.draw_ui_button(canvas, "Prguse", 2027, 2028, 2029, sx, top + 45 + size as i32 * 48, 12, 8);

        // CountBar 与 PositionBar
        let count_h: i32 = match size { 0 => 21, 1 => 69, _ => 116 };
        self.draw_image(canvas, "Prguse", 2012 + size, CHAT_X + 622, top + 16, false);
        let pos_y = if len > 1 {
            top + 16 + ((count_h - 14) as f32 * start as f32 / (len - 1) as f32) as i32
        } else {
            top + 16
        };
        self.draw_ui_button(canvas, "Prguse", 2015, 2016, 2017, CHAT_X + 619, pos_y, 8, 14);
    }

    fn draw_chat_control_bar(&mut self, canvas: &mut Canvas<Window>) {
        let y = chat_bar_y(self.chat_size);
        self.draw_image(canvas, "Prguse", 2034, CHAT_X, y, false);
        // 频道过滤按钮：Normal / Shout / Whisper / Lover / Mentor / Group / Guild
        const XS: [i32; 7] = [12, 34, 56, 78, 100, 122, 144];
        const BASES: [usize; 7] = [2036, 2039, 2042, 2045, 2048, 2051, 2054];
        for i in 0..7 {
            let bx = CHAT_X + XS[i];
            let base = BASES[i];
            if self.chat_filter == i {
                self.draw_image(canvas, "Prguse", base + 2, bx, y + 1, false);
            } else {
                self.draw_ui_button(canvas, "Prguse", base, base + 1, base + 2, bx, y + 1, 22, 13);
            }
        }
        self.draw_ui_button(canvas, "Prguse", 2004, 2005, 2006, CHAT_X + 166, y + 1, 22, 13);
        self.draw_ui_button(canvas, "Prguse", 2057, 2058, 2059, CHAT_X + 574, y + 1, 22, 13);
        self.draw_ui_button(canvas, "Prguse", 2060, 2061, 2062, CHAT_X + 596, y + 1, 22, 13);
    }

    // -----------------------------------------------------------------------
    // 腰带栏（BeltDialog，6 个物品格）
    // -----------------------------------------------------------------------

    fn belt_cell_origin(&self, i: usize) -> (i32, i32) {
        if self.belt_flipped {
            (3, 200 + i as i32 * 35 + 12)
        } else {
            let top = belt_top_y(self.chat_size);
            (BELT_X + i as i32 * 35 + 12, top + 3)
        }
    }

    fn draw_belt(&mut self, canvas: &mut Canvas<Window>) {
        let items: Vec<Option<UserItemView>> = (0..6)
            .map(|i| self.game.inventory.get(i).cloned())
            .collect();
        if self.belt_flipped {
            self.draw_image(canvas, "Prguse", 1944, 0, 200, false);
            for i in 0..6 {
                let (cx, cy) = self.belt_cell_origin(i);
                let item = items[i].clone();
                let selected = item.as_ref().map(|it| self.game.selected_item == Some(it.unique_id)).unwrap_or(false);
                self.draw_item_cell(canvas, cx, cy, item, selected);
                let num = (i + 1).to_string();
                self.draw_text(canvas, &num, -1, 200 + 11 + i as i32 * 35 - 2, 10, Color::WHITE);
            }
            self.draw_ui_button(canvas, "Prguse", 1935, 1936, 1937, 3, 222, 16, 16);
            self.draw_ui_button(canvas, "Prguse", 1938, 1939, 1940, 19, 222, 16, 16);
        } else {
            let top = belt_top_y(self.chat_size);
            self.draw_image(canvas, "Prguse", 1932, BELT_X, top, false);
            for i in 0..6 {
                let (cx, cy) = self.belt_cell_origin(i);
                let item = items[i].clone();
                let selected = item.as_ref().map(|it| self.game.selected_item == Some(it.unique_id)).unwrap_or(false);
                self.draw_item_cell(canvas, cx, cy, item, selected);
                let num = (i + 1).to_string();
                self.draw_text(canvas, &num, BELT_X + 8 + i as i32 * 35, top + 2 - 2, 10, Color::WHITE);
            }
            self.draw_ui_button(canvas, "Prguse", 1926, 1927, 1928, BELT_X + 222, top + 3, 16, 16);
            self.draw_ui_button(canvas, "Prguse", 1923, 1924, 1925, BELT_X + 222, top + 19, 16, 16);
        }
    }

    // -----------------------------------------------------------------------
    // 小地图（MiniMapDialog）与持久按钮
    // -----------------------------------------------------------------------

    fn draw_minimap_panel(&mut self, canvas: &mut Canvas<Window>) {
        let (mx, my) = (MINIMAP_X, 0);
        let small = self.minimap_small;
        let (frame, height) = if small { (2091, 45) } else { (2090, 154) };
        self.draw_image(canvas, "Prguse", frame, mx, my, false);
        let footer_y = height - 23;

        // 大地图模式：地图底图裁剪绘制（MMap.Lib 帧 mini_map）与彩点。
        if !small {
            let map_idx = self.game.mini_map;
            let map_w = self.game.map_width;
            let map_h = self.game.map_height;
            if map_idx > 0 && map_w > 0 && map_h > 0 {
                let frame = self.gfx.image("MMap", map_idx as usize).map(|t| {
                    let q = t.query();
                    (q.width as f32, q.height as f32)
                });
                if let Some((mw, mh)) = frame {
                    let scale_x = mw / map_w as f32;
                    let scale_y = mh / map_h as f32;
                    let mut vx = (scale_x * self.game.x as f32) as i32 - 60;
                    let mut vy = (scale_y * self.game.y as f32) as i32 - 54;
                    if vx + 120 >= mw as i32 { vx = mw as i32 - 120; }
                    if vy + 108 >= mh as i32 { vy = mh as i32 - 108; }
                    if vx < 0 { vx = 0; }
                    if vy < 0 { vy = 0; }
                    let vw = (mw as i32 - vx).clamp(0, 120);
                    let vh = (mh as i32 - vy).clamp(0, 108);
                    if vw > 0 && vh > 0 {
                        self.draw_src(canvas, "MMap", map_idx as usize,
                            (vx, vy, vw, vh), (mx + 3, my + 22, vw, vh));
                    }

                    // 彩点：玩家/队友蓝、其他玩家白、NPC 绿、怪红（跳过死亡与物品）
                    let start_x = vx as f32 / scale_x;
                    let start_y = vy as f32 / scale_y;
                    let dot = |canvas: &mut Canvas<Window>, gx: i32, gy: i32, color: Color| {
                        let px = mx + 3 + ((gx as f32 - start_x) * scale_x) as i32;
                        let py = my + 22 + ((gy as f32 - start_y) * scale_y) as i32;
                        if in_rect(px, py, mx + 3, my + 22, vw, vh) {
                            canvas.set_draw_color(color);
                            let _ = canvas.fill_rect(Rect::new(px, py, 2, 2));
                        }
                    };
                    dot(canvas, self.game.x, self.game.y, Color::RGB(0, 0, 255));
                    let others: Vec<(i32, i32, bool)> = self.game.others.values()
                        .map(|p| (p.x, p.y, p.dead)).collect();
                    for (x, y, dead) in others {
                        if !dead { dot(canvas, x, y, Color::WHITE); }
                    }
                    let npcs: Vec<(i32, i32)> = self.game.npcs.values().map(|n| (n.x, n.y)).collect();
                    for (x, y) in npcs {
                        dot(canvas, x, y, Color::RGB(0, 255, 50));
                    }
                    let mons: Vec<(i32, i32, bool)> = self.game.monsters.values()
                        .map(|m| (m.x, m.y, m.dead)).collect();
                    for (x, y, dead) in mons {
                        if !dead { dot(canvas, x, y, Color::RGB(255, 0, 0)); }
                    }
                }
            }
        }

        // 地图名与坐标（小地图模式底栏上移到 y=22）
        let title = self.game.map_title.clone();
        self.draw_centered(canvas, &title, mx + 2, my + 2, 110, 18, 11, Color::WHITE);
        let loc = format!("{}, {}", self.game.x, self.game.y);
        self.draw_centered(canvas, &loc, mx + 46, my + footer_y, 56, 18, 10, Color::WHITE);

        // 按钮：邮件 / 大地图 / 灯光 / 折叠（位置随帧高度变化）
        self.draw_ui_button(canvas, "Prguse", 2099, 2100, 2101, mx + 4, my + footer_y, 20, 20);
        self.draw_ui_button(canvas, "Prguse", 2096, 2097, 2098, mx + 25, my + footer_y, 20, 20);
        self.draw_ui_button(canvas, "Prguse", 2102, 2103, 2104, mx + 109, my + 3, 16, 15);
        self.draw_image(canvas, "Prguse", 2093, mx + 102, my + footer_y, false);

        // DuraStatusPanel 按钮（原版挂在 MiniMap 下方，随小地图帧高度变化；开启面板时用 2110 帧）
        let dx = MINIMAP_X + 86 + 20;
        let dy = height;
        if self.show_dura {
            self.draw_image(canvas, "Prguse", 2110, dx, dy, false);
        } else {
            self.draw_ui_button(canvas, "Prguse", 2113, 2111, 2112, dx, dy, 20, 19);
        }

        if self.show_dura {
            self.draw_dura_panel(canvas);
        }
    }

    /// 原版 `CharacterDuraPanel`（Prguse/2105，位于 ScreenW-61,200；内部各部位对应 2122..2160 帧）。
    fn draw_dura_panel(&mut self, canvas: &mut Canvas<Window>) {
        let (px, py) = (W - 61, 200);
        self.draw_image(canvas, "Prguse", 2105, px, py, false);
        let (bx, by) = (px + 3, py + 3);
        self.draw_image(canvas, "Prguse", 2162, bx, by, false);

        // 各部位：槽位、相对 Background 的位置、健康/受损/危险三帧（元组含尺寸，仅用于定位）。
        const PIECES: [(usize, i32, i32, usize, usize, usize); 14] = [
            (0, 4, 5, 2125, 2126, 2127),     // Weapon
            (1, 16, 11, 2149, 2150, 2151),   // Armour
            (2, 24, 3, 2155, 2156, 2157),    // Helmet
            (3, 44, 5, 2146, 2147, 2148),    // Torch
            (4, 3, 67, 2122, 2123, 2124),    // Necklace
            (5, 3, 43, 2143, 2144, 2145),    // BraceletL
            (6, 43, 43, 2143, 2144, 2145),   // BraceletR
            (7, 3, 54, 2131, 2132, 2133),    // RingL
            (8, 43, 54, 2131, 2132, 2133),   // RingR
            (9, 16, 54, 2134, 2135, 2136),   // Amulet
            (10, 23, 23, 2158, 2159, 2160),  // Belt
            (11, 17, 43, 2152, 2153, 2154),  // Boots
            (12, 30, 54, 2137, 2137, 2137),  // Stone（仅持久为 0 时显示 2137）
            (13, 43, 68, 2140, 2141, 2142),  // Mount
        ];
        let equipment: Vec<Option<UserItemView>> = (0..14)
            .map(|slot| self.game.equipment.get(slot).and_then(|e| e.as_ref()).map(|(_, it)| it.clone()))
            .collect();
        for &(slot, ox, oy, healthy, warning, danger) in PIECES.iter() {
            let Some(item) = equipment.get(slot).cloned().flatten() else { continue; };
            let frame = match slot {
                9 => {
                    // 护身符按叠加上限 5000 分三档：>2500 正常、<=2500 警告、<=1000 危险。
                    if item.count == 0 { None }
                    else if item.count > 2500 { Some(healthy) }
                    else if item.count > 1000 { Some(warning) }
                    else { Some(danger) }
                }
                12 => {
                    // 原版 Stone 仅持久归零时画 2137。
                    if item.current_dura == 0 { Some(healthy) } else { None }
                }
                _ => {
                    if item.current_dura == 0 {
                        None
                    } else {
                        let warn = item.max_dura / 2;
                        let danger_at = item.max_dura / 5;
                        if item.current_dura > warn { Some(healthy) }
                        else if item.current_dura > danger_at { Some(warning) }
                        else { Some(danger) }
                    }
                }
            };
            if let Some(frame) = frame {
                self.draw_image(canvas, "Prguse", frame, bx + ox, by + oy, false);
            }
        }
    }

    /// 原版 `ChatOptionDialog`（Title/466 过滤页、Title/467 聊天页，224x180，居中）。
    fn draw_chat_options(&mut self, canvas: &mut Canvas<Window>) {
        let (dx, dy) = ((W - 224) / 2, (H - 180) / 2);
        let tab = self.chat_options_tab;
        self.draw_image(canvas, "Title", if tab == 0 { 466 } else { 467 }, dx, dy, false);

        // 页签与关闭按钮
        self.draw_image(canvas, "Title", if tab == 0 { 463 } else { 462 }, dx + 8, dy + 8, false);
        self.draw_image(canvas, "Title", if tab == 0 { 464 } else { 465 }, dx + 78, dy + 8, false);
        self.draw_ui_button(canvas, "Prguse2", 360, 361, 362, dx + 198, dy + 3, 21, 21);

        if tab == 0 {
            let any_on = self.chat_filters.iter().any(|b| *b);
            self.draw_image(canvas, "Prguse", if any_on { 2086 } else { 2087 }, dx + 74, dy + 47, false);
            // (x, y, 开启帧, 关闭帧, 过滤器下标)
            const BOXES: [(i32, i32, usize, usize, usize); 8] = [
                (40, 69, 2070, 2071, 0),   // General
                (40, 92, 2074, 2075, 1),   // Whisper
                (40, 115, 2072, 2073, 2),  // Shout
                (40, 138, 2084, 2085, 3),  // System
                (135, 69, 2076, 2077, 4),  // Lover
                (135, 92, 2078, 2079, 5),  // Mentor
                (135, 115, 2080, 2081, 6), // Group
                (135, 138, 2082, 2083, 7), // Guild
            ];
            for &(x, y, on, off, idx) in BOXES.iter() {
                let frame = if self.chat_filters[idx] { on } else { off };
                self.draw_image(canvas, "Prguse", frame, dx + x, dy + y, false);
            }
        } else {
            let hover = |x, y| self.ui_mouse_in(x, y, 60, 25);
            let off_hover = hover(dx + 45, dy + 90);
            let on_hover = hover(dx + 115, dy + 90);
            let off_frame = if self.transparent_chat { 470 } else if off_hover { 472 } else { 471 };
            let on_frame = if self.transparent_chat {
                if on_hover { 475 } else { 474 }
            } else {
                473
            };
            self.draw_image(canvas, "Title", off_frame, dx + 45, dy + 90, false);
            self.draw_image(canvas, "Title", on_frame, dx + 115, dy + 90, false);
        }
    }

    // -----------------------------------------------------------------------
    // 系统设置（OptionDialog）与主菜单（MenuDialog）
    // -----------------------------------------------------------------------

    /// 原版 `OptionDialog`（Title/411，260x356，居中）：开关行 + 音量条 + 窗口缩放。
    fn draw_option_dialog(&mut self, canvas: &mut Canvas<Window>) {
        let (dx, dy) = option_origin();
        self.draw_image(canvas, "Title", 411, dx, dy, false);
        self.draw_ui_button(canvas, "Prguse2", 360, 361, 362, dx + OPTION_W - 26, dy + 5, 21, 21);

        let values = [
            self.skill_mode, self.skill_bar, self.effect, self.drop_view,
            self.name_view, self.hp_view, self.observe, self.new_move,
        ];
        for (row, &value) in values.iter().enumerate() {
            let y = OPTION_ROWS[row];
            let lib = if row == 7 { "Title" } else { "Prguse2" };
            let (on_f, off_f, on_p, off_p) = option_row_frames(row as u8, value);
            let on_hover = self.ui_mouse_in(dx + 159, dy + y, 36, 17);
            let off_hover = self.ui_mouse_in(dx + 201, dy + y, 36, 17);
            let on_idx = if on_hover && self.mouse_down { on_p } else { on_f };
            let off_idx = if off_hover && self.mouse_down { off_p } else { off_f };
            self.draw_image(canvas, lib, on_idx, dx + 159, dy + y, false);
            self.draw_image(canvas, lib, off_idx, dx + 201, dy + y, false);
        }

        // 音量条（Prguse2/468 76x19 裁剪，滑块 Prguse/20 8x22）
        self.draw_option_volume(canvas, dx, dy, 225, 218, self.volume);
        self.draw_option_volume(canvas, dx, dy, 251, 244, self.music_volume);

        // 底部窗口缩放行（rowY = Size.Height - 34）
        let row_y = OPTION_H - 34;
        self.draw_text(canvas, "窗口缩放", dx + 40, dy + row_y - 1, 11, Color::RGB(230, 210, 170));
        for (pct, label, x) in SCALE_OPTIONS {
            let color = if self.ui_scale == pct { Color::RGB(255, 210, 80) } else { Color::GRAY };
            self.draw_text(canvas, label, dx + x, dy + row_y - 1, 11, color);
        }
    }

    fn draw_option_volume(&mut self, canvas: &mut Canvas<Window>, dx: i32, dy: i32,
                          bar_y: i32, slider_y: i32, value: u8) {
        let pct = value.min(100) as i32;
        let w = ((76 - 2) * pct) / 100;
        if w > 0 {
            self.draw_src(canvas, "Prguse2", 468, (0, 0, w, 19), (dx + 159, dy + bar_y, w, 19));
        }
        let sx = if w > 0 { dx + 159 + w } else { dx + 159 };
        self.draw_image(canvas, "Prguse", 20, sx, dy + slider_y, false);
    }

    /// 拖动音量条：x 相对音量条左端（宽 76）换算 0..100。
    pub(crate) fn option_volume_drag(&mut self, x: f32, _y: f32) {
        if !self.show_option { return; }
        let Some(which) = self.volume_drag else { return; };
        let (dx, _) = option_origin();
        let local = x - (dx + 159) as f32;
        let pct = ((local / 76.0) * 100.0).floor().clamp(0.0, 100.0) as u8;
        if which == 0 { self.volume = pct; } else { self.music_volume = pct; }
    }

    /// 原版 `ChangeSkillMode(ctrl)`：`None` 对应左键（~）按钮，`Some(true)` 对应右键（Ctrl）按钮。
    pub(crate) fn change_skill_mode(&mut self, ctrl: Option<bool>) {
        if self.skill_mode || ctrl == Some(true) {
            self.skill_mode = false;
            self.push_hint("技能模式：Ctrl + F1~F8 释放第二栏");
        } else if !self.skill_mode || ctrl == Some(false) {
            self.skill_mode = true;
            self.push_hint("技能模式：按住 ~ + F1~F8 释放第二栏");
        }
    }

    fn option_click(&mut self, row: u8, on: bool) {
        match row {
            0 => {
                if on {
                    self.change_skill_mode(None);
                } else {
                    self.change_skill_mode(Some(true));
                }
            }
            1 => self.skill_bar = on,
            2 => self.effect = on,
            3 => self.drop_view = on,
            4 => self.name_view = on,
            5 => {
                self.hp_view = on;
                self.push_hint(if on { "HP/MP 显示：数值/上限" } else { "HP/MP 显示：经典分栏" });
            }
            6 => {
                self.observe = on;
                self.send(ClientMessage::Chat { message: "@ALLOWOBSERVE".into() });
                self.push_hint(if on { "已请求开启观察模式" } else { "已请求关闭观察模式" });
            }
            7 => {
                self.new_move = on;
                self.push_hint(if on { "已切换为新移动方式" } else { "已切换为经典移动方式" });
            }
            _ => {}
        }
    }

    /// 原版 `MenuDialog`（Title/567，36x282）：退出/登出/帮助/按键/排行榜/宠物/坐骑/钓鱼/
    /// 好友/师徒/婚姻/组队/行会。
    fn draw_menu_dialog(&mut self, canvas: &mut Canvas<Window>) {
        let (dx, dy) = menu_origin();
        self.draw_image(canvas, "Title", 567, dx, dy, false);
        // 顺序：Exit, Logout, Help, KeyboardLayout, Ranking, Creature, Mount,
        // Fishing, Friend, Mentor, Relationship, Group, Guild（Crafting @107 在原版隐藏）
        const BUTTONS: [(&str, usize, usize, usize, i32); 13] = [
            ("Title", 633, 634, 635, 12),
            ("Title", 636, 637, 638, 31),
            ("Prguse", 1970, 1971, 1972, 50),
            ("Prguse", 1973, 1974, 1975, 69),
            ("Prguse", 2000, 2001, 2002, 88),
            ("Prguse2", 431, 432, 433, 126),
            ("Prguse", 1976, 1977, 1978, 145),
            ("Prguse", 1979, 1980, 1981, 164),
            ("Prguse", 1982, 1983, 1984, 183),
            ("Prguse", 1985, 1986, 1987, 202),
            ("Prguse", 1988, 1989, 1990, 221),
            ("Prguse", 1991, 1992, 1993, 240),
            ("Prguse", 1994, 1995, 1996, 259),
        ];
        for (lib, normal, hover, pressed, y) in BUTTONS {
            self.draw_ui_button(canvas, lib, normal, hover, pressed, dx + 3, dy + y, 32, 18);
        }
    }

    // -----------------------------------------------------------------------
    // 技能栏（SkillBarDialog × 2）
    // -----------------------------------------------------------------------

    fn draw_skill_bars(&mut self, canvas: &mut Canvas<Window>) {
        for bar in 0..2usize {
            let (bx, by) = if bar == 0 { (0, 0) } else { (216, 0) };
            self.draw_image(canvas, "Prguse", 2193, bx + 12, by, false);
            self.draw_image(canvas, "Prguse", 2190, bx, by, false);
            self.draw_ui_button_idle(canvas, "Prguse", 2247, bx, by, 16, 28);
            let num = (bar + 1).to_string();
            self.draw_centered(canvas, &num, bx, by + 1, 10, 25, 9, Color::WHITE);

            for slot in 0..8usize {
                let key = skill_bar_key(bar, slot);
                let magic = self.game.magics.iter().find(|m| m.key == key).cloned();
                let cx = bx + slot as i32 * 25 + 15;
                let cy = by + 3;
                if let Some(magic) = magic {
                    self.draw_image(canvas, "MagIcon", magic.icon as usize * 2, cx, cy, false);
                } else {
                    let label = format!("F{}", slot + 1);
                    self.draw_text(canvas, &label, bx + slot as i32 * 25 + 13, by - 2, 9, Color::WHITE);
                }
            }
        }
    }

    fn draw_ui_button_idle(&mut self, canvas: &mut Canvas<Window>, lib: &str, index: usize,
                           x: i32, y: i32, w: i32, h: i32) {
        let _ = (w, h);
        self.draw_image(canvas, lib, index, x, y, false);
    }

    // -----------------------------------------------------------------------
    // 物品格（36x32）与背包 / 装备格
    // -----------------------------------------------------------------------

    fn draw_item_cell(&mut self, canvas: &mut Canvas<Window>, x: i32, y: i32,
                      item: Option<UserItemView>, selected: bool) {
        let hovered = self.ui_mouse_in(x, y, 36, 32);
        if let Some(item) = item {
            if selected {
                self.ui_fill(canvas, x, y, 36, 32, Color::RGBA(90, 90, 90, 200));
            }
            let idx = item.image as usize;
            let (tw, th) = self.gfx.true_size("Items", idx);
            let ox = (36 - tw) / 2;
            let oy = (32 - th) / 2;
            self.draw_image(canvas, "Items", idx, x + ox, y + oy, false);
            if selected {
                self.ui_fill(canvas, x, y, 36, 32, Color::RGBA(60, 60, 60, 120));
            }
            if item.count > 1 {
                let txt = item.count.to_string();
                let (tw2, th2) = self.text_metrics(&txt, 10, Color::RGB(255, 255, 0));
                self.draw_text(canvas, &txt, x + 36 - tw2 - 1, y + 32 - th2 - 1, 10, Color::RGB(255, 255, 0));
            }
            if selected || hovered {
                self.ui_fill(canvas, x, y, 36, 32, Color::RGBA(255, 125, 125, 55));
                self.ui_stroke(canvas, x, y, 36, 32, Color::RGB(0, 255, 0));
            }
        }
    }

    // -----------------------------------------------------------------------
    // 背包（InventoryDialog，316x236，默认位于 (0,0)）
    // -----------------------------------------------------------------------

    fn inventory_page(&self) -> usize {
        if self.game_inventory_page == 1 { 1 } else { 0 }
    }

    fn draw_inventory_dialog(&mut self, canvas: &mut Canvas<Window>) {
        let (bx, by) = (0, 0);
        self.draw_image(canvas, "Title", 196, bx, by, false);
        let page = self.inventory_page();

        // 页签：第一页 ItemButton 197/737，第二页 ItemButton2 738/168
        let tab1 = if page == 0 { 197 } else { 737 };
        let tab2 = if page == 0 { 738 } else { 168 };
        self.draw_image(canvas, "Title", tab1, bx + 6, by + 7, false);
        self.draw_image(canvas, "Title", tab2, bx + 76, by + 7, false);
        self.draw_image(canvas, "Title", 739, bx + 146, by + 7, false);

        // 关闭 / 回收 / 整理刷新
        self.draw_ui_button(canvas, "Prguse2", 360, 361, 362, bx + 289, by + 3, 21, 21);
        self.draw_ui_button(canvas, "Prguse2", 366, 367, 368, bx + 291, by + 212, 13, 15);
        // 第二背包全解锁（86 格）时右上角显示刷新按钮
        self.draw_ui_button(canvas, "Prguse2", 277, 278, 279, bx + 241, by + 6, 24, 24);

        // 金币 / 空格数 / 负重条
        let gold = format_thousands(self.game.gold as i64);
        self.draw_left_vcenter(canvas, &gold, bx + 40, by + 212, 111, 14, 11, Color::WHITE);
        let free = self.game.stats.as_ref().map(|s| s.free_slots).unwrap_or(0);
        self.draw_left_vcenter(canvas, &free.to_string(), bx + 268, by + 212, 26, 14, 11, Color::WHITE);
        if let Some(s) = self.game.stats.clone() {
            if s.bag_weight > 0 && s.cur_bag_weight > 0 {
                let pct = (s.cur_bag_weight as f32 / s.bag_weight as f32).clamp(0.0, 1.0);
                let (lib, idx) = if pct <= 0.50 {
                    ("Prguse", 24)
                } else if pct <= 0.75 {
                    ("UI_32bit", 471)
                } else {
                    ("UI_32bit", 470)
                };
                let bw = ((81 - 3) as f32 * pct) as i32;
                self.draw_src(canvas, lib, idx, (0, 0, bw, 6), (bx + 182, by + 217, bw, 6));
            }
        }

        // 40 个物品格
        for i in 0..40usize {
            let x = (i % 8) as i32;
            let y = (i / 8) as i32;
            let (cx, cy) = inventory_cell_pos(x, y);
            let slot = inventory_page_slot(page, i);
            let item = self.game.inventory.get(slot).cloned();
            let selected = item.as_ref().map(|it| self.game.selected_item == Some(it.unique_id)).unwrap_or(false);
            self.draw_item_cell(canvas, bx + cx, by + cy, item, selected);
        }
    }

    // -----------------------------------------------------------------------
    // 人物（CharacterDialog，264x378，位于 (760,0)）
    // -----------------------------------------------------------------------

    fn draw_character_dialog(&mut self, canvas: &mut Canvas<Window>) {
        let (dx, dy) = (CHAR_X, CHAR_Y);
        self.draw_image(canvas, "Title", 504, dx, dy, false);

        let class_id = self.game.class_id.min(4) as usize;
        self.draw_image(canvas, "Prguse", 100 + class_id, dx + 15, dy + 33, false);
        let name = self.game.name.clone();
        self.draw_centered(canvas, &name, dx, dy + 12, 264, 20, 12, Color::WHITE);
        self.draw_ui_button(canvas, "Prguse2", 360, 361, 362, dx + 241, dy + 3, 21, 21);

        let page = self.char_page.min(3);
        // 页签只绘制当前激活的那一个（同 C#：非当前页签 Index=-1）
        let tab_x = [8, 70, 132, 194][page as usize];
        self.draw_image(canvas, "Title", 500 + page as usize, dx + tab_x, dy + 70, false);

        let (px, py) = (CHAR_PAGE_X, CHAR_PAGE_Y);
        match page {
            0 => self.draw_character_page(canvas, px, py, dx, dy),
            1 => self.draw_status_page(canvas, px, py),
            2 => self.draw_state_page(canvas, px, py),
            _ => self.draw_skill_page(canvas, px, py),
        }
    }

    fn equipped_items(&self) -> Vec<Option<UserItemView>> {
        (0..14usize)
            .map(|s| self.game.equipment.get(s).and_then(|e| e.as_ref()).map(|(_, it)| it.clone()))
            .collect()
    }

    fn draw_character_page(&mut self, canvas: &mut Canvas<Window>, px: i32, py: i32, dx: i32, dy: i32) {
        let gender = self.game.gender;
        self.draw_image(canvas, "Prguse", if gender == 0 { 340 } else { 341 }, px, py, false);

        // 原版 CharacterPage.AfterDraw 里未限定的 `DisplayLocation` 是 CharacterDialog 的原点
        // （不是 CharacterPage 的 (8,90)），StateItem/翅膀/头发的帧偏移都相对对话框左上角叠加。
        let equips = self.equipped_items();
        let alive = |it: &UserItemView| it.current_dura > 0 || it.max_dura == 0;
        let armour = equips[1].as_ref().filter(|it| alive(it));
        let wing = armour.map(|it| it.effect).unwrap_or(0);
        if wing == 1 || wing == 2 {
            let wing_off = if wing == 1 { 2 } else { 4 };
            let gender_off = if gender == 0 { 0 } else { 1 };
            self.draw_image_add(canvas, "Prguse2", 1200 + wing_off + gender_off, dx, dy, true);
        }
        if let Some(it) = armour {
            let image = it.image as usize;
            self.draw_image(canvas, "StateItem", image, dx, dy, true);
        }
        if let Some(it) = equips[0].as_ref() {
            let image = it.image as usize;
            self.draw_image(canvas, "StateItem", image, dx, dy, true);
        }
        if let Some(it) = equips[2].as_ref() {
            let image = it.image as usize;
            self.draw_image(canvas, "StateItem", image, dx, dy, true);
        } else {
            let mut hair = 441 + self.game.hair as i32
                + if self.game.class_id == 3 { 20 } else { 0 }
                + if gender == 0 { 0 } else { 40 };
            if hair < 441 { hair = 441; }
            let (ox, oy) = if self.game.class_id == 3 {
                if gender == 0 { (6, 25) } else { (4, 18) }
            } else {
                (0, 0)
            };
            self.draw_image(canvas, "Prguse", hair as usize, dx + ox, dy + oy, true);
        }

        // 14 个装备格
        for slot in 0..14usize {
            let (sx, sy) = EQUIP_SLOTS[slot];
            let item = equips[slot].clone();
            self.draw_item_cell(canvas, px + sx, py + sy, item, false);
        }
    }

    fn draw_stat_row(&mut self, canvas: &mut Canvas<Window>, px: i32, py: i32, row: i32, value: &str) {
        self.draw_text(canvas, value, px + 126, py + 20 + 18 * row - 2, 11, Color::WHITE);
    }

    fn draw_status_page(&mut self, canvas: &mut Canvas<Window>, px: i32, py: i32) {
        self.draw_image(canvas, "Title", 506, px, py, false);
        let s = self.game.stats.clone().unwrap_or_else(|| CharacterStatsView {
            max_hp: self.game.max_hp,
            max_mp: self.game.max_mp,
            exp: self.game.exp,
            ..Default::default()
        });
        let rows = [
            format!("{}/{}", self.game.hp, s.max_hp.max(1)),
            format!("{}/{}", self.game.mp, s.max_mp.max(1)),
            format!("{}-{}", s.min_ac, s.max_ac),
            format!("{}-{}", s.min_mac, s.max_mac),
            format!("{}-{}", s.min_dc, s.max_dc),
            format!("{}-{}", s.min_mc, s.max_mc),
            format!("{}-{}", s.min_sc, s.max_sc),
            format!("{}%", s.crit),
            format!("{}", s.crit_damage),
            format!("{}", s.attack_speed),
            format!("+{}", s.accuracy),
            format!("+{}", s.agility),
            format!("{}", s.luck),
        ];
        for (i, row) in rows.iter().enumerate() {
            self.draw_stat_row(canvas, px, py, i as i32, row);
        }
    }

    fn draw_state_page(&mut self, canvas: &mut Canvas<Window>, px: i32, py: i32) {
        self.draw_image(canvas, "Title", 507, px, py, false);
        let s = self.game.stats.clone().unwrap_or_default();
        let exp_pct = if s.max_experience > 0 {
            (s.exp as f64 / s.max_experience as f64).clamp(0.0, 1.0) * 100.0
        } else {
            0.0
        };
        let rows = [
            format!("{exp_pct:.2}%"),
            format!("{}/{}", s.cur_bag_weight, s.bag_weight),
            format!("{}/{}", s.cur_wear_weight, s.wear_weight),
            format!("{}/{}", s.cur_hand_weight, s.hand_weight),
            format!("+{}", s.magic_resist),
            format!("+{}", s.poison_resist),
            format!("+{}", s.health_recovery),
            format!("+{}", s.spell_recovery),
            format!("+{}", s.poison_recovery),
            format!("+{}", s.holy),
            format!("+{}", s.freezing),
            format!("+{}", s.poison_attack),
        ];
        for (i, row) in rows.iter().enumerate() {
            self.draw_stat_row(canvas, px, py, i as i32, row);
        }
    }

    fn draw_skill_page(&mut self, canvas: &mut Canvas<Window>, px: i32, py: i32) {
        self.draw_image(canvas, "Title", 508, px, py, false);
        let total = self.game.magics.len();
        let start = (self.char_start / 7) * 7;
        let magics: Vec<ClientMagicView> = self.game.magics.iter().skip(start).take(7).cloned().collect();
        for (i, magic) in magics.iter().enumerate() {
            let ex = px + 8;
            let ey = py + 8 + i as i32 * 33;
            let icon_idx = magic.icon as usize * 2;
            let hovered = self.ui_mouse_in(ex + 36, ey, 24, 24);
            if hovered && self.mouse_down {
                self.draw_image(canvas, "MagIcon2", icon_idx + 1, ex + 36, ey, false);
            } else {
                self.draw_image(canvas, "MagIcon2", icon_idx, ex + 36, ey, false);
            }
            self.draw_image(canvas, "Title", 516, ex + 73, ey + 7, false);
            self.draw_image(canvas, "Title", 517, ex + 73, ey + 19, false);
            self.draw_text(canvas, &magic.level.to_string(), ex + 88, ey + 2 - 2, 11, Color::WHITE);
            let name = truncate_chars(&magic.name, 10);
            self.draw_text(canvas, &name, ex + 109, ey + 2 - 2, 11, Color::WHITE);
            let exp_text = match magic.level {
                0 => format!("{}/{}", magic.experience, magic.need1),
                1 => format!("{}/{}", magic.experience, magic.need2),
                2 => format!("{}/{}", magic.experience, magic.need3),
                _ => "-".to_string(),
            };
            self.draw_text(canvas, &exp_text, ex + 109, ey + 15 - 2, 10, Color::RGB(220, 220, 220));
            let key_text = skill_key_text(magic.key);
            if !key_text.is_empty() {
                self.draw_text(canvas, &key_text, ex + 2, ey + 2 - 2, 10, Color::WHITE);
            }
        }
        let _ = total;
        // 翻页按钮（Back 398/399 @(90,250)，Next 396/397 @(140,250)）
        self.draw_two_state_button(canvas, "Prguse", 398, 399, px + 90, py + 250, 16, 14);
        self.draw_two_state_button(canvas, "Prguse", 396, 397, px + 140, py + 250, 16, 14);
    }

    // -----------------------------------------------------------------------
    // BuffsDialog / HeroBehaviourPanel
    // -----------------------------------------------------------------------

    fn draw_buffs_dialog(&mut self, canvas: &mut Canvas<Window>) {
        let (bx, by) = (W - 170, 0); // 854, 0
        self.draw_image(canvas, "Prguse2", 20, bx, by, false);
        self.draw_ui_button(canvas, "Prguse2", 7, 8, 9, bx, by, 16, 15);
        let buffs: Vec<String> = self.game.buffs.iter().map(|(label, _)| label.clone()).collect();
        if !buffs.is_empty() {
            let count = buffs.len().to_string();
            self.draw_centered(canvas, &count, bx + 12, by + 8, 32, 18, 12, Color::RGB(255, 255, 0));
        }
        if self.show_buffs_expanded && !buffs.is_empty() {
            let pw = 150;
            let ph = buffs.len() as i32 * 14 + 8;
            self.ui_fill(canvas, bx, by + 36, pw, ph, Color::RGBA(16, 16, 16, 220));
            self.ui_stroke(canvas, bx, by + 36, pw, ph, Color::RGB(170, 140, 80));
            for (i, label) in buffs.iter().enumerate() {
                let text = truncate_chars(label, 18);
                self.draw_text(canvas, &text, bx + 5, by + 39 + i as i32 * 14, 10, Color::WHITE);
            }
        }
    }

    fn draw_hero_behaviour(&mut self, canvas: &mut Canvas<Window>) {
        for i in 0..4 {
            let x = 165 + i as i32 * 16;
            let y = MAIN_Y + 37;
            self.draw_image(canvas, "Prguse", 1840 + i, x, y, false);
        }
    }

    // -----------------------------------------------------------------------
    // 物品提示（Tooltip）
    // -----------------------------------------------------------------------

    fn item_tooltip_at(&self, ix: i32, iy: i32) -> Option<String> {
        if self.show_character && self.char_page == 0 {
            for slot in 0..14usize {
                let (sx, sy) = EQUIP_SLOTS[slot];
                if in_rect(ix, iy, CHAR_PAGE_X + sx, CHAR_PAGE_Y + sy, 36, 32) {
                    if let Some(it) = self.game.equipment.get(slot).and_then(|e| e.as_ref()) {
                        return Some(it.1.name.clone());
                    }
                }
            }
        }
        if self.show_bag {
            let page = self.inventory_page();
            for i in 0..40usize {
                let (cx, cy) = inventory_cell_pos((i % 8) as i32, (i / 8) as i32);
                if in_rect(ix, iy, cx, cy, 36, 32) {
                    if let Some(it) = self.game.inventory.get(inventory_page_slot(page, i)) {
                        return Some(it.name.clone());
                    }
                }
            }
        }
        if self.show_belt {
            for i in 0..6usize {
                let (cx, cy) = self.belt_cell_origin(i);
                if in_rect(ix, iy, cx, cy, 32, 32) {
                    if let Some(it) = self.game.inventory.get(i) {
                        return Some(it.name.clone());
                    }
                }
            }
        }
        None
    }

    fn draw_tooltip(&mut self, canvas: &mut Canvas<Window>, name: &str) {
        let (tw, th) = self.text_metrics(name, 12, Color::WHITE);
        let w = tw + 12;
        let h = th + 8;
        let mut x = self.mouse.0 as i32 + 14;
        let mut y = self.mouse.1 as i32 + 12;
        if x + w > W - 2 { x = W - w - 2; }
        if y + h > H - 2 { y = H - h - 2; }
        if x < 2 { x = 2; }
        if y < 2 { y = 2; }
        self.ui_fill(canvas, x, y, w, h, Color::RGBA(10, 10, 10, 235));
        self.ui_stroke(canvas, x, y, w, h, Color::RGB(210, 190, 140));
        self.draw_text(canvas, name, x + 4, y + 1, 12, Color::WHITE);
    }

    // -----------------------------------------------------------------------
    // 游戏画面总绘制（世界 → HUD → 面板，顺序同原版 GameScene）
    // -----------------------------------------------------------------------

    pub(crate) fn draw_game_frame(&mut self, canvas: &mut Canvas<Window>) {
        canvas.set_draw_color(Color::RGB(8, 10, 12));
        canvas.clear();
        self.draw_world(canvas);

        self.draw_main_dialog(canvas);
        self.draw_chat_dialog(canvas);
        self.draw_chat_control_bar(canvas);
        if self.show_bag {
            self.draw_inventory_dialog(canvas);
        }
        if self.show_belt {
            self.draw_belt(canvas);
        }
        self.draw_minimap_panel(canvas);
        if self.show_character {
            self.draw_character_dialog(canvas);
        }
        self.draw_buffs_dialog(canvas);
        self.draw_hero_behaviour(canvas);
        if self.skill_bar {
            self.draw_skill_bars(canvas);
        }

        if self.show_chat_options {
            self.draw_chat_options(canvas);
        }
        if self.show_option {
            self.draw_option_dialog(canvas);
        }
        if self.show_menu {
            self.draw_menu_dialog(canvas);
        }
        if let Some(dialog) = self.game.npc_dialog.clone() {
            self.draw_npc_dialog(canvas, &dialog);
        }
        if let Some(name) = self.item_tooltip_at(self.mouse.0 as i32, self.mouse.1 as i32) {
            self.draw_tooltip(canvas, &name);
        }
    }

    // -----------------------------------------------------------------------
    // 游戏内点击
    // -----------------------------------------------------------------------

    /// 光标是否落在当前打开的任何界面控件上（含技能栏、面板、聊天框、小地图、主界面栏）。
    /// 用于按住鼠标移动时判断“鼠标在界面还是地图上”，与原版 `MouseControl` 语义一致。
    pub(crate) fn mouse_over_ui(&self, ix: i32, iy: i32) -> bool {
        if self.show_option {
            let (ox, oy) = option_origin();
            if in_rect(ix, iy, ox, oy, OPTION_W, OPTION_H) { return true; }
        }
        if self.show_menu {
            let (mx, my) = menu_origin();
            if in_rect(ix, iy, mx, my, MENU_W, MENU_H) { return true; }
        }
        if iy >= MAIN_Y { return true; }
        let size = self.chat_size;
        if in_rect(ix, iy, CHAT_X, chat_bar_y(size), 632, 16) { return true; }
        if in_rect(ix, iy, CHAT_X, chat_top_y(size), 632, chat_height(size)) { return true; }
        let mini_h = if self.minimap_small { 45 } else { 154 };
        if in_rect(ix, iy, MINIMAP_X, 0, 128, mini_h) { return true; }
        if in_rect(ix, iy, MINIMAP_X + 86 + 20, mini_h, 20, 19) { return true; }
        if self.show_dura && in_rect(ix, iy, W - 61, 200, 64, 85) { return true; }
        if self.show_chat_options && in_rect(ix, iy, (W - 224) / 2, (H - 180) / 2, 224, 180) {
            return true;
        }
        if in_rect(ix, iy, W - 170, 0, 44, 34) { return true; }
        if self.show_buffs_expanded
            && in_rect(ix, iy, W - 170, 36, 150, self.game.buffs.len() as i32 * 14 + 8)
        {
            return true;
        }
        // 两栏技能栏（固定在左上角 0..432 × 0..28），可在设置中关闭。
        if self.skill_bar && in_rect(ix, iy, 0, 0, 432, 28) { return true; }
        if self.show_character && in_rect(ix, iy, CHAR_X, CHAR_Y, 264, 378) { return true; }
        if self.show_bag && in_rect(ix, iy, 0, 0, 316, 236) { return true; }
        if self.show_belt {
            let over_belt = if self.belt_flipped {
                in_rect(ix, iy, 0, 200, 40, 241)
            } else {
                in_rect(ix, iy, BELT_X, belt_top_y(size), 240, 38)
            };
            if over_belt { return true; }
        }
        false
    }

    /// 鼠标按下：界面控件由内部处理，世界区域交给拾取/NPC/攻击与按住移动。
    /// 返回 `true` 表示本次按下被界面或世界交互实体消费（松开前不触发按住移动）。
    pub(crate) fn game_click_btn(&mut self, x: f32, y: f32, button: u8, double: bool) -> bool {
        let (ix, iy) = (x as i32, y as i32);
        if self.game.npc_dialog.is_some() || self.mouse_over_ui(ix, iy) {
            self.game_click_btn_inner(x, y, button, double);
            return true;
        }
        if button == 2 {
            self.game.selected_item = None;
        }
        self.world_click(ix, iy)
    }

    fn game_click_btn_inner(&mut self, x: f32, y: f32, button: u8, double: bool) {
        let (ix, iy) = (x as i32, y as i32);
        let left = button == 0;
        let right = button == 2;

        // 0. NPC 对话窗口（保留旧实现）
        if let Some(dialog) = self.game.npc_dialog.clone() {
            if in_rect(ix, iy, 460, 392, 100, 28) {
                self.game.npc_dialog = None;
                return;
            }
            let mut iy_line = 122;
            for line in &dialog.lines {
                for part in parse_dialog_parts(line) {
                    if part.key.is_some() && iy_line <= iy && iy <= iy_line + 20 && ix >= 272 && ix <= 748 {
                        self.game.last_npc_object_id = Some(dialog.object_id);
                        self.send(ClientMessage::CallNpc { object_id: dialog.object_id, key: part.key.unwrap() });
                        return;
                    }
                    iy_line += 22;
                }
            }
            return;
        }

        // 0.2 系统设置对话框（原版 OptionDialog，居中 260x356，Sort=true）
        if self.show_option {
            let (dx, dy) = option_origin();
            if in_rect(ix, iy, dx + OPTION_W - 26, dy + 5, 21, 21) {
                self.show_option = false;
                self.volume_drag = None;
                return;
            }
            for (row, &y) in OPTION_ROWS.iter().enumerate() {
                if in_rect(ix, iy, dx + 159, dy + y, 36, 17) {
                    self.option_click(row as u8, true);
                    return;
                }
                if in_rect(ix, iy, dx + 201, dy + y, 36, 17) {
                    self.option_click(row as u8, false);
                    return;
                }
            }
            if in_rect(ix, iy, dx + 159, dy + 225, 76, 19) && left {
                self.volume_drag = Some(0);
                self.option_volume_drag(x, y);
                return;
            }
            if in_rect(ix, iy, dx + 159, dy + 251, 76, 19) && left {
                self.volume_drag = Some(1);
                self.option_volume_drag(x, y);
                return;
            }
            let row_y = OPTION_H - 34;
            for (pct, _, sx) in SCALE_OPTIONS {
                if in_rect(ix, iy, dx + sx, dy + row_y, 30, 16) {
                    self.ui_scale = pct;
                    self.push_hint(&format!("窗口缩放：{pct}%"));
                    return;
                }
            }
            if in_rect(ix, iy, dx, dy, OPTION_W, OPTION_H) { return; }
        }

        // 0.3 主菜单（原版 MenuDialog，Title/567 @(W-36, MAIN_Y-267)）
        if self.show_menu {
            let (dx, dy) = menu_origin();
            const ROW_YS: [i32; 13] = [
                12, 31, 50, 69, 88, 126, 145, 164, 183, 202, 221, 240, 259,
            ];
            for (i, &ry) in ROW_YS.iter().enumerate() {
                if in_rect(ix, iy, dx + 3, dy + ry, 32, 18) {
                    match i {
                        0 => {
                            self.show_menu = false;
                            self.quit_requested = true;
                        }
                        1 => {
                            self.show_menu = false;
                            self.send(ClientMessage::Logout);
                        }
                        2 => self.push_hint("帮助暂未开放"),
                        3 => self.push_hint("按键设置暂未开放"),
                        4 => self.push_hint("排行榜暂未开放"),
                        5 => self.push_hint("宠物系统暂未开放"),
                        6 => self.push_hint("坐骑系统暂未开放"),
                        7 => self.push_hint("钓鱼系统暂未开放"),
                        8 => self.push_hint("好友系统暂未开放"),
                        9 => self.push_hint("师徒系统暂未开放"),
                        10 => self.push_hint("婚姻系统暂未开放"),
                        11 => self.push_hint("组队系统暂未开放"),
                        12 => self.push_hint("行会系统暂未开放"),
                        _ => {}
                    }
                    return;
                }
            }
            if in_rect(ix, iy, dx, dy, MENU_W, MENU_H) { return; }
        }

        // 0.5 聊天设置对话框（原版 ChatOptionDialog，居中 224x180）
        if self.show_chat_options {
            let (dx, dy) = ((W - 224) / 2, (H - 180) / 2);
            if in_rect(ix, iy, dx + 198, dy + 3, 21, 21) {
                self.show_chat_options = false;
                return;
            }
            if in_rect(ix, iy, dx + 8, dy + 8, 72, 24) {
                self.chat_options_tab = 0;
                return;
            }
            if in_rect(ix, iy, dx + 78, dy + 8, 72, 24) {
                self.chat_options_tab = 1;
                return;
            }
            if self.chat_options_tab == 0 {
                if in_rect(ix, iy, dx + 74, dy + 47, 16, 13) {
                    let turn_on = !self.chat_filters.iter().any(|b| *b);
                    for f in self.chat_filters.iter_mut() { *f = turn_on; }
                    return;
                }
                const BOXES: [(i32, i32, usize); 8] = [
                    (40, 69, 0), (40, 92, 1), (40, 115, 2), (40, 138, 3),
                    (135, 69, 4), (135, 92, 5), (135, 115, 6), (135, 138, 7),
                ];
                for &(x, y, idx) in BOXES.iter() {
                    if in_rect(ix, iy, dx + x, dy + y, 16, 13) {
                        self.chat_filters[idx] = !self.chat_filters[idx];
                        return;
                    }
                }
            } else {
                if in_rect(ix, iy, dx + 45, dy + 90, 60, 25) {
                    self.transparent_chat = false;
                    return;
                }
                if in_rect(ix, iy, dx + 115, dy + 90, 60, 25) {
                    self.transparent_chat = true;
                    return;
                }
            }
            if in_rect(ix, iy, dx, dy, 224, 180) { return; }
        }

        // 1. 技能栏（两栏，位于最上层；可由设置面板关闭）
        if self.skill_bar {
            for bar in 0..2usize {
                let (bx, by) = if bar == 0 { (0, 0) } else { (216, 0) };
                if in_rect(ix, iy, bx, by, 16, 28) {
                    // 原版切换绑定按钮点击只调用 Update()，不切换栏位。
                    return;
                }
                for slot in 0..8usize {
                    let cx = bx + slot as i32 * 25 + 15;
                    if in_rect(ix, iy, cx, by + 3, 24, 24) {
                        // 空槽位（没有绑定技能）不拦截点击，避免挡住下层背包/人物面板。
                        let key = skill_bar_key(bar, slot);
                        let bound = self.game.magics.iter().any(|m| m.key == key)
                            || (bar == 0 && !self.game.magics.iter().any(|m| m.key > 0)
                                && slot < self.game.magics.len());
                        if bound {
                            if left { self.cast_bar_slot(bar, slot); }
                            return;
                        }
                    }
                }
            }
        }

        // 2. 人物面板
        if self.show_character {
            let (dx, dy) = (CHAR_X, CHAR_Y);
            if in_rect(ix, iy, dx, dy, 264, 378) {
                if in_rect(ix, iy, dx + 241, dy + 3, 21, 21) {
                    self.show_character = false;
                    return;
                }
                for (page, tx) in [8, 70, 132, 194].iter().enumerate() {
                    if in_rect(ix, iy, dx + *tx, dy + 70, 64, 20) {
                        self.char_page = page as u8;
                        return;
                    }
                }
                if self.char_page == 0 {
                    for slot in 0..14usize {
                        let (sx, sy) = EQUIP_SLOTS[slot];
                        if in_rect(ix, iy, CHAR_PAGE_X + sx, CHAR_PAGE_Y + sy, 36, 32) {
                            if left || right {
                                let has = self.game.equipment.get(slot)
                                    .and_then(|e| e.as_ref()).is_some();
                                if has {
                                    self.send(ClientMessage::RemoveItem { slot: slot as u8 });
                                }
                            }
                            return;
                        }
                    }
                } else if self.char_page == 3 {
                    if in_rect(ix, iy, CHAR_PAGE_X + 90, CHAR_PAGE_Y + 250, 16, 14) {
                        if self.char_start >= 7 { self.char_start -= 7; }
                        return;
                    }
                    if in_rect(ix, iy, CHAR_PAGE_X + 140, CHAR_PAGE_Y + 250, 16, 14) {
                        if self.char_start + 7 < self.game.magics.len() { self.char_start += 7; }
                        return;
                    }
                    for i in 0..7usize {
                        if in_rect(ix, iy, CHAR_PAGE_X + 8, CHAR_PAGE_Y + 8 + i as i32 * 33, 231, 33) {
                            return;
                        }
                    }
                }
                return;
            }
        }

        // 3. 背包
        if self.show_bag {
            let (bx, by) = (0, 0);
            if in_rect(ix, iy, bx, by, 316, 236) {
                if in_rect(ix, iy, bx + 289, by + 3, 21, 21) {
                    self.show_bag = false;
                    return;
                }
                if in_rect(ix, iy, bx + 6, by + 7, 72, 23) {
                    self.game_inventory_page = 0;
                    self.game.selected_item = None;
                    return;
                }
                if in_rect(ix, iy, bx + 76, by + 7, 72, 23) {
                    self.game_inventory_page = 1;
                    self.game.selected_item = None;
                    return;
                }
                if in_rect(ix, iy, bx + 146, by + 7, 72, 23) {
                    self.push_hint("任务背包暂未开放");
                    return;
                }
                if in_rect(ix, iy, bx + 241, by + 6, 24, 24) {
                    self.push_hint("整理背包暂未开放");
                    return;
                }
                if in_rect(ix, iy, bx + 291, by + 212, 13, 15) {
                    self.push_hint("回收功能暂未开放");
                    return;
                }
                let page = self.inventory_page();
                for i in 0..40usize {
                    let (cx, cy) = inventory_cell_pos((i % 8) as i32, (i / 8) as i32);
                    if in_rect(ix, iy, bx + cx, by + cy, 36, 32) {
                        let item = self.game.inventory.get(inventory_page_slot(page, i)).cloned();
                        if let Some(item) = item {
                            if right || double {
                                self.use_or_equip_item(&item);
                            } else if left {
                                self.game.selected_item = if self.game.selected_item == Some(item.unique_id) {
                                    None
                                } else {
                                    Some(item.unique_id)
                                };
                            }
                        } else if left {
                            self.game.selected_item = None;
                        }
                        return;
                    }
                }
                return;
            }
        }

        // 4. 腰带栏
        if self.show_belt {
            let (ox, oy, w, h) = if self.belt_flipped {
                (0, 200, 40, 241)
            } else {
                (BELT_X, belt_top_y(self.chat_size), 240, 38)
            };
            if (!self.belt_flipped && in_rect(ix, iy, ox, oy, w, h))
                || (self.belt_flipped && in_rect(ix, iy, ox, oy, w, h))
            {
                let (close_r, rotate_r) = if self.belt_flipped {
                    ((3, 222, 16, 16), (19, 222, 16, 16))
                } else {
                    ((ox + 222, oy + 19, 16, 16), (ox + 222, oy + 3, 16, 16))
                };
                if in_rect(ix, iy, close_r.0, close_r.1, close_r.2, close_r.3) {
                    self.show_belt = false;
                    return;
                }
                if in_rect(ix, iy, rotate_r.0, rotate_r.1, rotate_r.2, rotate_r.3) {
                    self.belt_flipped = !self.belt_flipped;
                    return;
                }
                for i in 0..6usize {
                    let (cx, cy) = self.belt_cell_origin(i);
                    if in_rect(ix, iy, cx, cy, 32, 32) {
                        let item = self.game.inventory.get(i).cloned();
                        if let Some(item) = item {
                            if right || double {
                                self.use_or_equip_item(&item);
                            } else if left {
                                self.game.selected_item = if self.game.selected_item == Some(item.unique_id) {
                                    None
                                } else {
                                    Some(item.unique_id)
                                };
                            }
                        }
                        return;
                    }
                }
                return;
            }
        }

        // 5. 小地图与持久按钮（折叠模式帧高 45，底栏按钮 y = 帧高 - 23）
        let mini_h = if self.minimap_small { 45 } else { 154 };
        let footer_y = mini_h - 23;
        if in_rect(ix, iy, MINIMAP_X, 0, 128, mini_h) {
            if in_rect(ix, iy, MINIMAP_X + 109, 3, 16, 15) {
                self.minimap_small = !self.minimap_small;
            } else if in_rect(ix, iy, MINIMAP_X + 4, footer_y, 20, 20) {
                self.push_hint("邮件暂未开放");
            } else if in_rect(ix, iy, MINIMAP_X + 25, footer_y, 20, 20) {
                self.push_hint("大地图暂未开放");
            }
            return;
        }
        if in_rect(ix, iy, MINIMAP_X + 86 + 20, mini_h, 20, 19) {
            self.show_dura = !self.show_dura;
            return;
        }
        if self.show_dura && in_rect(ix, iy, W - 61, 200, 64, 85) {
            return;
        }

        // 6. Buff 栏
        if in_rect(ix, iy, W - 170, 0, 16, 15) {
            self.show_buffs_expanded = !self.show_buffs_expanded;
            return;
        }
        if self.show_buffs_expanded
            && in_rect(ix, iy, W - 170, 36, 150, self.game.buffs.len() as i32 * 14 + 8)
        {
            return;
        }
        if in_rect(ix, iy, W - 170, 0, 44, 34) {
            return;
        }

        // 7. 主界面功能按钮
        let by = MAIN_Y;
        let b = |dx: i32| W - dx;
        if in_rect(ix, iy, b(96), by + 76, 20, 20) {
            self.show_bag = !self.show_bag;
            return;
        }
        if in_rect(ix, iy, b(119), by + 76, 20, 20) {
            if self.show_character && self.char_page == 0 {
                self.show_character = false;
            } else {
                self.show_character = true;
                self.char_page = 0;
            }
            return;
        }
        if in_rect(ix, iy, b(73), by + 76, 20, 20) {
            if self.show_character && self.char_page == 3 {
                self.show_character = false;
            } else {
                self.show_character = true;
                self.char_page = 3;
            }
            return;
        }
        if in_rect(ix, iy, b(50), by + 76, 20, 20) {
            self.push_hint("任务日志暂未开放");
            return;
        }
        if in_rect(ix, iy, b(27), by + 76, 20, 20) {
            self.show_option = !self.show_option;
            if !self.show_option { self.volume_drag = None; }
            return;
        }
        if in_rect(ix, iy, b(55), by + 35, 38, 38) {
            self.show_menu = !self.show_menu;
            return;
        }
        if in_rect(ix, iy, b(105), by + 35, 40, 38) {
            self.push_hint("商城暂未开放");
            return;
        }
        if in_rect(ix, iy, b(160), by + 65, 20, 20) || in_rect(ix, iy, b(160), by + 90, 20, 20) {
            self.push_hint("英雄系统暂未开放");
            return;
        }
        for i in 0..4 {
            if in_rect(ix, iy, 165 + i as i32 * 16, by + 37, 16, 17) {
                self.push_hint("英雄系统暂未开放");
                return;
            }
        }

        // 8. 聊天控制条
        let bar_y = chat_bar_y(self.chat_size);
        if in_rect(ix, iy, CHAT_X, bar_y, 632, 16) {
            const XS: [i32; 7] = [12, 34, 56, 78, 100, 122, 144];
            for (i, ox) in XS.iter().enumerate() {
                if in_rect(ix, iy, CHAT_X + *ox, bar_y + 1, 22, 13) {
                    self.chat_filter = i;
                    return;
                }
            }
            if in_rect(ix, iy, CHAT_X + 166, bar_y + 1, 22, 13) {
                self.push_hint("交易暂未开放");
                return;
            }
            if in_rect(ix, iy, CHAT_X + 574, bar_y + 1, 22, 13) {
                let old_lines = chat_line_count(self.chat_size);
                let top_line = self.chat_start;
                self.chat_size = (self.chat_size + 1) % 3;
                let new_lines = chat_line_count(self.chat_size);
                // 保持底边锚定：按行差调整顶部行号
                self.chat_start = top_line.saturating_add(old_lines).saturating_sub(new_lines);
                let max_start = self.visible_chat_len().saturating_sub(new_lines);
                if self.chat_start > max_start { self.chat_start = max_start; }
                return;
            }
            if in_rect(ix, iy, CHAT_X + 596, bar_y + 1, 22, 13) {
                self.show_chat_options = !self.show_chat_options;
                return;
            }
            return;
        }

        // 9. 聊天框（滚动、输入）
        let size = self.chat_size;
        let top = chat_top_y(size);
        if in_rect(ix, iy, CHAT_X, top, 632, chat_height(size)) {
            let sx = CHAT_X + 618;
            let len = self.visible_chat_len();
            let lines = chat_line_count(size);
            let max_start = len.saturating_sub(lines);
            if in_rect(ix, iy, sx, top + 1, 12, 8) {
                self.chat_start = 0;
            } else if in_rect(ix, iy, sx, top + 9, 12, 6) {
                self.chat_start = self.chat_start.saturating_sub(1);
            } else if in_rect(ix, iy, sx, top + 39 + size as i32 * 48, 12, 6) {
                self.chat_start = (self.chat_start + 1).min(max_start);
            } else if in_rect(ix, iy, sx, top + 45 + size as i32 * 48, 12, 8) {
                self.chat_start = max_start;
            } else if in_rect(ix, iy, CHAT_X + 1, top + 54 + size as i32 * 48, 627, 13) {
                self.focus = InputFocus::Chat;
            }
            return;
        }

        // 界面空白处不触发世界点击（世界区域由 game_click_btn 统一处理）。
        if right {
            self.game.selected_item = None;
        }
    }

    fn use_or_equip_item(&mut self, item: &UserItemView) {
        if item.name.contains('药') || item.name.contains('卷') {
            self.send(ClientMessage::UseItem { unique_id: item.unique_id });
        } else {
            let slot = item_slot_hint(&item.name);
            self.send(ClientMessage::EquipItem { unique_id: item.unique_id, slot });
        }
    }

    /// 世界点击（拾取 / NPC / 攻击）。返回 `true` 表示命中交互实体并已消费本次点击。
    fn world_click(&mut self, ix: i32, iy: i32) -> bool {
        let (wx, wy) = screen_to_cell_pos(self.game.x, self.game.y, ix, iy);
        let gold_ids: Vec<u32> = self.game.ground_gold.iter()
            .filter(|(_, g)| (g.1, g.2) == (wx, wy)).map(|(id, _)| *id).collect();
        if let Some(id) = gold_ids.first() {
            self.send(ClientMessage::PickUp { object_id: *id });
            return true;
        }
        let item_ids: Vec<u32> = self.game.ground_items.iter()
            .filter(|(_, it)| (it.x, it.y) == (wx, wy)).map(|(id, _)| *id).collect();
        if let Some(id) = item_ids.first() {
            self.send(ClientMessage::PickUp { object_id: *id });
            return true;
        }
        let npc_id = self.game.npcs.iter()
            .find(|(_, n)| (n.x - wx).abs() <= 1 && (n.y - wy).abs() <= 1)
            .map(|(id, _)| *id);
        if let Some(id) = npc_id {
            self.game.last_npc_object_id = Some(id);
            self.send(ClientMessage::CallNpc { object_id: id, key: "@main".into() });
            return true;
        }
        let target = self.game.monsters.iter()
            .filter(|(_, m)| (m.x - wx).abs() <= 2 && (m.y - wy).abs() <= 2)
            .min_by_key(|(_, m)| (m.x - wx).abs() + (m.y - wy).abs())
            .map(|(id, m)| (*id, m.x, m.y));
        if let Some((id, mx, my)) = target {
            let direction = direction_from_cell_delta(mx - self.game.x, my - self.game.y).unwrap_or(0);
            self.game.direction = direction;
            self.game.target = Some(id);
            self.send(ClientMessage::Attack { direction, spell: 0 });
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn main_and_chat_layout_matches_crystal_1024x768() {
        assert_eq!(MAIN_Y, 616, "Prguse/1 高 152，底部对齐 768");
        assert_eq!(chat_top_y(0), 671);
        assert_eq!(chat_top_y(1), 623);
        assert_eq!(chat_top_y(2), 575);
        assert_eq!(chat_height(0), 68);
        assert_eq!(chat_height(1), 116);
        assert_eq!(chat_height(2), 164);
        assert_eq!(chat_frame_index(0), 2221);
        assert_eq!(chat_frame_index(1), 2224);
        assert_eq!(chat_frame_index(2), 2227);
        assert_eq!(chat_bar_y(0), 656);
        assert_eq!(belt_top_y(0), 618);
        assert_eq!(chat_line_count(0), 4);
        assert_eq!(chat_line_count(1), 7);
        assert_eq!(chat_line_count(2), 11);
    }

    #[test]
    fn inventory_grid_positions_and_pages_follow_inventory_dialog() {
        assert_eq!(inventory_cell_pos(0, 0), (9, 37));
        assert_eq!(inventory_cell_pos(7, 0), (7 * 36 + 9 + 7, 37));
        // 第二行 y=1：y*32 + 37 + y → 70
        assert_eq!(inventory_cell_pos(0, 1), (9, 70));
        // 第二页在同样的 5 行位置显示槽位 46..85
        assert_eq!(inventory_page_slot(0, 0), 6);
        assert_eq!(inventory_page_slot(0, 39), 45);
        assert_eq!(inventory_page_slot(1, 0), 46);
        assert_eq!(inventory_page_slot(1, 39), 85);
        assert_eq!(inventory_cell_pos(0, 5).1, inventory_cell_pos(0, 0).1);
    }

    #[test]
    fn equipment_slots_match_character_page_coordinates() {
        // 武器/衣服/头盔在顶部，左列 8/170..，右列 203/..，底部 242 行
        assert_eq!(EQUIP_SLOTS[0], (123, 7)); // Weapon
        assert_eq!(EQUIP_SLOTS[1], (163, 7)); // Armour
        assert_eq!(EQUIP_SLOTS[2], (203, 7)); // Helmet
        assert_eq!(EQUIP_SLOTS[9], (8, 242)); // Amulet
        assert_eq!(EQUIP_SLOTS[10], (88, 242)); // Belt
        assert_eq!(EQUIP_SLOTS[11], (48, 242)); // Boots
        assert_eq!(EQUIP_SLOTS[12], (128, 242)); // Stone
        assert_eq!(EQUIP_SLOTS[13], (203, 62)); // Mount
        assert_eq!(CHAR_PAGE_X, 768);
        assert_eq!(CHAR_PAGE_Y, 90);
    }

    #[test]
    fn skill_bar_bindings_and_key_labels_follow_magic_button() {
        assert_eq!(skill_bar_key(0, 0), 1);
        assert_eq!(skill_bar_key(0, 7), 8);
        assert_eq!(skill_bar_key(1, 0), 9);
        assert_eq!(skill_bar_key(1, 7), 16);
        assert_eq!(skill_key_text(0), "");
        assert_eq!(skill_key_text(1), "F1");
        assert_eq!(skill_key_text(8), "F8");
        assert_eq!(skill_key_text(9), "CTRL\nF1");
        assert_eq!(skill_key_text(16), "CTRL\nF8");
        assert_eq!(skill_key_text(17), "Shift\nF1");
    }

    #[test]
    fn thousands_format_matches_gold_label() {
        assert_eq!(format_thousands(0), "0");
        assert_eq!(format_thousands(999), "999");
        assert_eq!(format_thousands(1000), "1,000");
        assert_eq!(format_thousands(1234567), "1,234,567");
        assert_eq!(format_thousands(-1234), "-1,234");
    }

    #[test]
    fn chat_scrolling_stays_within_bounds() {
        let mut app = App::new("127.0.0.1".into(), 7000, PathBuf::from("."), PathBuf::from("."));
        app.screen = Screen::Game;
        app.chat_size = 0;
        for i in 0..10 {
            app.game.chat.push(format!("line {i}"));
        }
        app.chat_start = 0;
        app.scroll_chat(-1);
        assert_eq!(app.chat_start, 1);
        app.scroll_chat(-100);
        assert_eq!(app.chat_start, 6, "底部：10 - 4 行");
        app.scroll_chat(100);
        assert_eq!(app.chat_start, 0);
        // 新消息到达时若停在底部则跟随
        app.chat_start = 6;
        app.game.chat.push("new".into());
        app.on_chat_message();
        assert_eq!(app.chat_start, 7);
    }

    #[test]
    fn clicking_main_buttons_toggles_panels() {
        let mut app = App::new("127.0.0.1".into(), 7000, PathBuf::from("."), PathBuf::from("."));
        app.screen = Screen::Game;
        let by = MAIN_Y;
        // 背包按钮 (W-96, by+76)
        app.game_click_btn((W - 96 + 5) as f32, (by + 76 + 5) as f32, 0, false);
        assert!(app.show_bag);
        app.game_click_btn((0 + 289 + 5) as f32, 3.0 + 5.0, 0, false);
        assert!(!app.show_bag, "背包关闭按钮");
        // 人物按钮打开人物页，技能按钮切到技能页并再次点击关闭
        app.game_click_btn((W - 119 + 5) as f32, (by + 76 + 5) as f32, 0, false);
        assert!(app.show_character);
        assert_eq!(app.char_page, 0);
        app.game_click_btn((W - 73 + 5) as f32, (by + 76 + 5) as f32, 0, false);
        assert!(app.show_character);
        assert_eq!(app.char_page, 3);
        app.game_click_btn((W - 73 + 5) as f32, (by + 76 + 5) as f32, 0, false);
        assert!(!app.show_character);
    }

    #[test]
    fn mouse_direction_covers_eight_directions_and_near_cells() {
        // 人物固定在视野中心格 (off_x, off_y) = (10, 11)，屏幕中心 (504, 368)。
        assert_eq!(mouse_move_direction((504.0, 100.0)), Some(0), "上");
        assert_eq!(mouse_move_direction((900.0, 100.0)), Some(1), "右上");
        assert_eq!(mouse_move_direction((1000.0, 368.0)), Some(2), "右");
        assert_eq!(mouse_move_direction((900.0, 700.0)), Some(3), "右下");
        assert_eq!(mouse_move_direction((504.0, 740.0)), Some(4), "下");
        assert_eq!(mouse_move_direction((50.0, 700.0)), Some(5), "左下");
        assert_eq!(mouse_move_direction((10.0, 368.0)), Some(6), "左");
        assert_eq!(mouse_move_direction((50.0, 50.0)), Some(7), "左上");
        // 2 格内按所在格方向（C# MouseDirection 的小范围分支）。
        assert_eq!(mouse_move_direction((560.0, 368.0)), Some(2));
        assert_eq!(mouse_move_direction((440.0, 300.0)), Some(7));
        assert_eq!(mouse_move_direction((600.0, 420.0)), Some(3));
        // 光标就在人物所在格：不移动。
        assert_eq!(mouse_move_direction((504.0, 368.0)), None);
    }

    #[test]
    fn holding_left_walks_right_runs_and_respects_ui() {
        let mut app = App::new("127.0.0.1".into(), 7000, PathBuf::from("."), PathBuf::from("."));
        app.screen = Screen::Game;
        app.game.x = 100;
        app.game.y = 100;
        app.game.direction = 0;
        let t0 = Instant::now();
        app.next_move_at = t0;

        // 左键按住 + 光标在正上方 → 走一步并进入 600ms 节流。
        app.mouse = (504.0, 100.0);
        app.mouse_left = true;
        app.update_mouse_movement(t0);
        assert_eq!(app.game.direction, 0);
        assert_eq!(app.next_move_at, t0 + Duration::from_millis(MOVE_STEP_MS));
        app.update_mouse_movement(t0);
        assert_eq!(app.next_move_at, t0 + Duration::from_millis(MOVE_STEP_MS), "节流期间不重复发步");

        // 节流期间移动光标到右侧：只转向（Turn），不推进下一步计时。
        app.mouse = (1000.0, 368.0);
        app.update_mouse_movement(t0);
        assert_eq!(app.game.direction, 2);

        // 改按右键：到达下一步时间后发送奔跑（同样 600ms 一步，服务端一次走两格）。
        app.mouse_left = false;
        app.mouse_right = true;
        app.update_mouse_movement(t0 + Duration::from_millis(MOVE_STEP_MS));
        assert_eq!(app.game.direction, 2);
        assert_eq!(app.next_move_at, t0 + Duration::from_millis(MOVE_STEP_MS * 2));

        // 光标移到界面区域（底部主界面）时按住不移动。
        app.mouse = (500.0, 700.0);
        let before = app.next_move_at;
        app.update_mouse_movement(t0 + Duration::from_millis(MOVE_STEP_MS * 3));
        assert_eq!(app.next_move_at, before);

        // 点击界面控件被消费（不触发按住移动），点击世界地面不消费。
        app.show_bag = true;
        assert!(app.game_click_btn(150.0, 15.0, 0, false), "背包页签应被界面消费");
        assert!(!app.game_click_btn(400.0, 300.0, 0, false), "世界地面不消费");

        // 攻击动作播完前不迈步；播完恢复按住移动。
        app.mouse = (504.0, 100.0);
        app.mouse_left = true;
        app.mouse_right = false;
        let t1 = t0 + Duration::from_millis(MOVE_STEP_MS * 4);
        app.next_move_at = t1;
        app.game.self_anim = Some(AnimState { action: ACT_ATTACK1, at: t1, from: (100, 100) });
        app.update_mouse_movement(t1 + Duration::from_millis(100));
        assert_eq!(app.next_move_at, t1, "攻击中不发送步进");
        app.update_mouse_movement(t1 + Duration::from_millis(600));
        assert_eq!(app.next_move_at, t1 + Duration::from_millis(MOVE_STEP_MS * 2));
    }

    #[test]
    fn inventory_page_tabs_and_cells_switch() {
        let mut item = UserItemView::default();
        item.unique_id = 1;
        item.name = "金创药(小)".into();
        item.image = 112;
        item.count = 3;
        let mut app = App::new("127.0.0.1".into(), 7000, PathBuf::from("."), PathBuf::from("."));
        app.screen = Screen::Game;
        app.show_bag = true;
        // 空背包：第一格 (9,37)
        app.game_click_btn(10.0, 38.0, 0, false);
        assert_eq!(app.game_inventory_page, 0);
        // 切第二页
        app.game_click_btn(76.0 + 10.0, 7.0 + 10.0, 0, false);
        assert_eq!(app.game_inventory_page, 1);
        app.game_click_btn(6.0 + 10.0, 7.0 + 10.0, 0, false);
        assert_eq!(app.game_inventory_page, 0);
        assert_eq!(app.item_tooltip_at(10, 38), None);
        // 腰带第 0 格放一个物品，tooltip 命中
        app.game.inventory.push(item);
        let (cx, cy) = app.belt_cell_origin(0);
        assert_eq!(app.item_tooltip_at(cx + 1, cy + 1).as_deref(), Some("金创药(小)"));
        // 背包槽位 6（第一页第一格）放入物品
        let mut sword = UserItemView::default();
        sword.unique_id = 2;
        sword.name = "木剑".into();
        sword.image = 30;
        sword.count = 1;
        while app.game.inventory.len() < 6 { app.game.inventory.push(UserItemView::default()); }
        app.game.inventory.push(sword);
        assert_eq!(app.item_tooltip_at(10, 38).as_deref(), Some("木剑"));
        // 第二页映射到槽位 46
        app.game_inventory_page = 1;
        assert_eq!(app.item_tooltip_at(10, 38), None);
    }

    #[test]
    fn minimap_fold_and_dura_panel_toggle_follow_original() {
        let mut app = App::new("127.0.0.1".into(), 7000, PathBuf::from("."), PathBuf::from("."));
        app.screen = Screen::Game;
        // 折叠按钮 ToggleButton @(MINIMAP_X+109, 3)
        app.game_click_btn((MINIMAP_X + 109 + 5) as f32, 3.0 + 5.0, 0, false);
        assert!(app.minimap_small);
        // 折叠后 DuraStatusPanel 按钮随帧高度 45 上移
        app.game_click_btn((MINIMAP_X + 86 + 20 + 5) as f32, 45.0 + 5.0, 0, false);
        assert!(app.show_dura);
        assert!(app.mouse_over_ui(MINIMAP_X + 86 + 20 + 1, 46), "持久按钮属于界面");
        // 再点一次关闭；展开小地图后按钮回到 y=154
        app.game_click_btn((MINIMAP_X + 86 + 20 + 5) as f32, 45.0 + 5.0, 0, false);
        assert!(!app.show_dura);
        app.game_click_btn((MINIMAP_X + 109 + 5) as f32, 3.0 + 5.0, 0, false);
        assert!(!app.minimap_small);
        app.game_click_btn((MINIMAP_X + 86 + 20 + 5) as f32, 154.0 + 5.0, 0, false);
        assert!(app.show_dura);
        // 持久面板区域点击被吞掉（不触发世界点击）
        assert!(app.mouse_over_ui(W - 61 + 10, 200 + 10));
    }

    #[test]
    fn chat_options_filter_and_transparency_follow_original() {
        let mut app = App::new("127.0.0.1".into(), 7000, PathBuf::from("."), PathBuf::from("."));
        app.screen = Screen::Game;
        app.game.push_chat("普通".into(), 0);
        app.game.push_chat("系统".into(), 2);
        app.game.push_chat("提示".into(), 3);
        assert_eq!(app.visible_chat_lines().len(), 3);
        // 聊天控制条设置按钮 @(CHAT_X+596, chat_bar_y+1, 22x13)
        let bar_y = chat_bar_y(app.chat_size);
        app.game_click_btn((CHAT_X + 596 + 5) as f32, (bar_y + 1 + 5) as f32, 0, false);
        assert!(app.show_chat_options);
        let (dx, dy) = ((W - 224) / 2, (H - 180) / 2);
        // 过滤页“普通”复选框 (40,69) 16x13：勾选后隐藏普通消息
        app.game_click_btn((dx + 40 + 4) as f32, (dy + 69 + 4) as f32, 0, false);
        assert!(app.chat_filters[0]);
        assert_eq!(app.visible_chat_lines().len(), 2);
        // 全选按钮 (74,47)：当前已有过滤开启（非 AllFiltersOff）→ 原版 ToggleAllFilters 全部关闭
        app.game_click_btn((dx + 74 + 4) as f32, (dy + 47 + 4) as f32, 0, false);
        assert!(app.chat_filters.iter().all(|b| !*b));
        assert_eq!(app.visible_chat_lines().len(), 3);
        // 全部关闭（AllFiltersOff）时再点全选 → 全部开启
        app.game_click_btn((dx + 74 + 4) as f32, (dy + 47 + 4) as f32, 0, false);
        assert!(app.chat_filters.iter().all(|b| *b));
        // 原版 ChatDialog.Update 的过滤 switch 不包含 Hint，提示消息始终显示。
        assert_eq!(app.visible_chat_lines().len(), 1, "Hint 不受过滤影响");
        // 再次点击全部关闭，恢复显示
        app.game_click_btn((dx + 74 + 4) as f32, (dy + 47 + 4) as f32, 0, false);
        assert!(app.chat_filters.iter().all(|b| !*b));
        assert_eq!(app.visible_chat_lines().len(), 3);
        // 切到聊天页，点“透明” (115,90)
        app.game_click_btn((dx + 78 + 10) as f32, (dy + 8 + 10) as f32, 0, false);
        assert_eq!(app.chat_options_tab, 1);
        app.game_click_btn((dx + 115 + 6) as f32, (dy + 90 + 6) as f32, 0, false);
        assert!(app.transparent_chat);
        // 关闭按钮 (198,3)
        app.game_click_btn((dx + 198 + 6) as f32, (dy + 3 + 6) as f32, 0, false);
        assert!(!app.show_chat_options);
        // 原版配色抽查
        assert_eq!(chat_style(0), (Color::WHITE, Color::BLACK));
        assert_eq!(chat_style(2).0, Color::RGB(255, 0, 0));
        assert_eq!(chat_style(3).1, Color::RGB(0, 100, 0));
    }

    #[test]
    fn option_dialog_toggles_settings_volume_and_scale_follow_original() {
        let mut app = App::new("127.0.0.1".into(), 7000, PathBuf::from("."), PathBuf::from("."));
        app.screen = Screen::Game;
        let by = MAIN_Y;
        // 主界面设置按钮 b(27) @(W-27, MAIN_Y+76) 打开 OptionDialog
        app.game_click_btn((W - 27 + 5) as f32, (by + 76 + 5) as f32, 0, false);
        assert!(app.show_option);
        let (dx, dy) = option_origin();
        assert_eq!((dx, dy), ((W - 260) / 2, (H - 356) / 2));
        assert_eq!((dx, dy), (382, 206), "原版 1024x768 居中");

        // 帧表抽查（OptionPanel_BeforeDraw）
        assert_eq!(option_row_frames(0, false), (450, 455, 451, 454));
        assert_eq!(option_row_frames(0, true), (452, 453, 451, 454));
        assert_eq!(option_row_frames(1, true), (458, 459, 457, 460));
        assert_eq!(option_row_frames(1, false), (456, 461, 457, 460));
        assert_eq!(option_row_frames(5, true), (464, 465, 463, 466));
        assert_eq!(option_row_frames(5, false), (462, 467, 463, 466));
        assert_eq!(option_row_frames(7, true), (853, 848, 853, 850));
        assert_eq!(option_row_frames(7, false), (851, 850, 853, 850));

        // 点击右按钮关闭技能栏/特效/掉落名字/名字显示
        for y in [93i32, 118, 143, 168] {
            app.game_click_btn((dx + 201 + 5) as f32, (dy + y + 5) as f32, 0, false);
        }
        assert!(!app.skill_bar);
        assert!(!app.effect);
        assert!(!app.drop_view);
        assert!(!app.name_view);
        // 左按钮重新打开
        app.game_click_btn((dx + 159 + 5) as f32, (dy + 93 + 5) as f32, 0, false);
        assert!(app.skill_bar);
        // HPView 右关左开
        app.game_click_btn((dx + 201 + 5) as f32, (dy + 193 + 5) as f32, 0, false);
        assert!(!app.hp_view);
        app.game_click_btn((dx + 159 + 5) as f32, (dy + 193 + 5) as f32, 0, false);
        assert!(app.hp_view);
        // 技能模式：右键 Ctrl 模式(false)，左键 ~ 模式(true) 再点回到 Ctrl 模式
        app.game_click_btn((dx + 201 + 5) as f32, (dy + 68 + 5) as f32, 0, false);
        assert!(!app.skill_mode);
        app.game_click_btn((dx + 159 + 5) as f32, (dy + 68 + 5) as f32, 0, false);
        assert!(app.skill_mode);
        app.game_click_btn((dx + 159 + 5) as f32, (dy + 68 + 5) as f32, 0, false);
        assert!(!app.skill_mode);
        // 新移动方式：默认关，点左开、点右关
        app.game_click_btn((dx + 159 + 5) as f32, (dy + 296 + 5) as f32, 0, false);
        assert!(app.new_move);
        app.game_click_btn((dx + 201 + 5) as f32, (dy + 296 + 5) as f32, 0, false);
        assert!(!app.new_move);

        // 音量条：点击 x=dx+159+38 → 50%；音乐条拖动到最右 → 100%，最左 → 0
        app.game_click_btn((dx + 159 + 38) as f32, (dy + 225 + 5) as f32, 0, false);
        assert_eq!(app.volume, 50);
        assert_eq!(app.volume_drag, Some(0));
        app.volume_drag = Some(1);
        app.option_volume_drag((dx + 159 + 76) as f32, 0.0);
        assert_eq!(app.music_volume, 100);
        app.option_volume_drag((dx + 159) as f32, 0.0);
        assert_eq!(app.music_volume, 0);
        app.volume_drag = None;

        // 窗口缩放行 (dx+230, dy+322) 宽 30 → 200%
        let row_y = 356 - 34;
        app.game_click_btn((dx + 230 + 5) as f32, (dy + row_y + 5) as f32, 0, false);
        assert_eq!(app.ui_scale, 200);
        app.game_click_btn((dx + 140 + 5) as f32, (dy + row_y + 5) as f32, 0, false);
        assert_eq!(app.ui_scale, 100);

        // 设置面板区域算界面：按住鼠标不移动
        assert!(app.mouse_over_ui(dx + 10, dy + 10));
        // 关闭按钮 @(Size.Width-26, 5)
        app.game_click_btn((dx + 260 - 26 + 5) as f32, (dy + 5 + 10) as f32, 0, false);
        assert!(!app.show_option);
        assert_eq!(app.volume_drag, None);
    }

    #[test]
    fn menu_dialog_lists_original_buttons_and_handles_logout_exit() {
        let mut app = App::new("127.0.0.1".into(), 7000, PathBuf::from("."), PathBuf::from("."));
        app.screen = Screen::Game;
        let by = MAIN_Y;
        // 主界面菜单按钮 b(55) @(W-55, MAIN_Y+35) 38x38
        app.game_click_btn((W - 55 + 5) as f32, (by + 35 + 5) as f32, 0, false);
        assert!(app.show_menu);
        let (dx, dy) = menu_origin();
        assert_eq!((dx, dy), (W - 36, MAIN_Y - 282 + 15));
        assert_eq!((dx, dy), (988, 349));
        // 右侧菜单区域原本在 MAIN_Y(616) 以上，仍应判定为界面
        assert!(app.mouse_over_ui(dx + 10, dy + 10));
        assert!(app.mouse_over_ui(dx + 10, 620), "菜单跨过主界面顶边也属于界面");

        // 点击帮助（第 2 项 y=50）写入提示且菜单保留
        let before = app.game.chat.len();
        app.game_click_btn((dx + 3 + 5) as f32, (dy + 50 + 5) as f32, 0, false);
        assert_eq!(app.game.chat.len(), before + 1);
        assert!(app.show_menu);
        // 点击登出（第 1 项 y=31）关闭菜单
        app.game_click_btn((dx + 3 + 5) as f32, (dy + 31 + 5) as f32, 0, false);
        assert!(!app.show_menu);
        assert!(!app.quit_requested);
        // 重新打开并点击退出游戏（第 0 项 y=12）
        app.game_click_btn((W - 55 + 5) as f32, (by + 35 + 5) as f32, 0, false);
        assert!(app.show_menu);
        app.game_click_btn((dx + 3 + 5) as f32, (dy + 12 + 5) as f32, 0, false);
        assert!(app.quit_requested);
        assert!(!app.show_menu);
        // 原版隐藏的 Crafting 位置（y=107）不应命中按钮
        app.show_menu = true;
        app.quit_requested = false;
        app.game_click_btn((dx + 3 + 5) as f32, (dy + 107 + 5) as f32, 0, false);
        assert!(app.show_menu);
        assert!(!app.quit_requested);
    }

    #[test]
    fn skill_mode_and_tilde_select_skill_bar_like_original_keybinds() {
        let mut app = App::new("127.0.0.1".into(), 7000, PathBuf::from("."), PathBuf::from("."));
        app.screen = Screen::Game;
        // 默认 Ctrl 模式（Settings.SkillMode=false）：F = 栏 1，Ctrl+F = 栏 2
        assert!(!app.skill_mode);
        assert_eq!(app.skill_bar_for_fkey(false), Some(0));
        assert_eq!(app.skill_bar_for_fkey(true), Some(1));
        // 切到 ~ 模式：F = 栏 1，Ctrl+F 不触发，~+F = 栏 2
        app.change_skill_mode(Some(false));
        assert!(app.skill_mode);
        assert_eq!(app.skill_bar_for_fkey(false), Some(0));
        assert_eq!(app.skill_bar_for_fkey(true), None);
        app.tilde_down = true;
        assert_eq!(app.skill_bar_for_fkey(true), Some(1));
        assert_eq!(app.skill_bar_for_fkey(false), Some(1));
        app.tilde_down = false;
        // Ctrl 按钮强制回到 Ctrl 模式
        app.change_skill_mode(Some(true));
        assert!(!app.skill_mode);
        assert_eq!(app.skill_bar_for_fkey(true), Some(1));
    }
}
