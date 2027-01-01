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
/// 交易窗口 `Prguse/389`（自己）与 `Prguse/390`（对方），均 204x152，底边 y = H - 350。
const TRADE_W: i32 = 204;
const TRADE_H: i32 = 152;
/// 自己交易窗口位置（C# `TradeDialog.Location = ((W/2)-204-10, H-350)`）。
pub(crate) fn trade_origin() -> (i32, i32) { ((W / 2) - TRADE_W - 10, H - 350) }
/// 对方交易窗口位置（C# `GuestTradeDialog.Location = ((W/2)+10, H-350)`）。
pub(crate) fn guest_trade_origin() -> (i32, i32) { (W / 2 + 10, H - 350) }
/// 交易格 `slot`（0..10）在窗口内的左上角：C# 按列优先 `slot = 2*x + y`，
/// 坐标 `x*36 + 10 + x, y*32 + 39 + y`（格 36x32）。
pub(crate) fn trade_cell_pos(slot: usize) -> (i32, i32) {
    let x = (slot / 2) as i32;
    let y = (slot % 2) as i32;
    (10 + x * 37, 39 + y * 33)
}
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

/// 仓储面板（原版 `StorageDialog` Prguse/586，位于 (0,0)）：基础 80 格，10 列 x 8 行。
const STORAGE_GRID_SLOTS: usize = 80;
const STORAGE_W: i32 = 386;
const STORAGE_H: i32 = 340;

pub(crate) fn storage_cell_pos(slot: usize) -> (i32, i32) {
    let col = (slot % 10) as i32;
    let row = (slot / 10) as i32;
    (10 + col * 37, 60 + row * 34)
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
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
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

    pub(crate) fn draw_centered(&mut self, canvas: &mut Canvas<Window>, text: &str,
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

    pub(crate) fn push_hint(&mut self, text: &str) {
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
        if self.game.dead { return; }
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
            if self.magic_cast_blocked(&magic) { return; }
            if self.weapon_spell_cast(&magic) { return; }
            let (x, y, direction) = self.magic_cast_target();
            self.send(ClientMessage::Magic {
                object_id: self.game.object_id,
                spell: magic.spell,
                direction,
                target_id: self.game.target.unwrap_or(0),
                x,
                y,
                spell_target_lock: false,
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
            .unwrap_or((self.game.exp, self.game.max_experience));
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
            .map(|i| self.inventory_item(i).cloned())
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
                    // 服务端下发的本图刷怪点：醒目的橙黄点（比实体点更亮），让怪物刷新分布可见。
                    let current_file = self.game.map_file.clone();
                    let spawns: Vec<(i32, i32)> = self.game.spawn_points.iter()
                        .filter(|s| s.map_file == current_file)
                        .map(|s| (s.x, s.y)).collect();
                    for (x, y) in spawns {
                        dot(canvas, x, y, Color::RGB(255, 170, 0));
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
        if which == 0 {
            self.volume = pct;
            if let Some(engine) = &self.sound { engine.set_volume(pct); }
        } else { self.music_volume = pct; }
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
                    // 武器技能开关状态角标：切换型开（C# `User.Thrusting` 等本地 bool）
                    // → 绿色描边；激活型生效中（`weapon_spells`，服务端 `S.SpellToggle` 下发）
                    // → 黄色描边。
                    if self.game.toggle_states.contains(&magic.spell) {
                        self.ui_stroke(canvas, cx, cy, 20, 20, Color::RGB(0, 255, 0));
                    } else if self.game.weapon_spells.contains(&magic.spell) {
                        self.ui_stroke(canvas, cx, cy, 20, 20, Color::RGB(255, 215, 0));
                    }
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

    /// 原版 `NPCDialog.Show`：NPC / 仓储打开时背包贴在对话框右侧 (Size.Width + 5, 0)。
    pub(crate) fn inventory_origin(&self) -> (i32, i32) {
        if self.game.npc_dialog.is_some() || self.game.storage_open { (445, 0) } else { (0, 0) }
    }

    fn draw_inventory_dialog(&mut self, canvas: &mut Canvas<Window>) {
        let (bx, by) = self.inventory_origin();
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
            let item = self.inventory_item(slot).cloned();
            let selected = item.as_ref().map(|it| self.game.selected_item == Some(it.unique_id)).unwrap_or(false);
            self.draw_item_cell(canvas, bx + cx, by + cy, item, selected);
        }
    }

    // -----------------------------------------------------------------------
    // 账号仓储（原版 `StorageDialog` Prguse/586，80 格）
    // -----------------------------------------------------------------------

    fn draw_storage_dialog(&mut self, canvas: &mut Canvas<Window>) {
        self.ui_fill(canvas, 0, 0, STORAGE_W, STORAGE_H, Color::RGBA(28, 30, 36, 245));
        self.ui_stroke(canvas, 0, 0, STORAGE_W, STORAGE_H, Color::RGB(120, 110, 85));
        self.draw_image(canvas, "Prguse", 586, 0, 0, false);
        self.draw_centered(canvas, "仓 库", 0, 8, STORAGE_W, 22, 13, Color::RGB(255, 220, 130));
        self.draw_ui_button(canvas, "Prguse2", 360, 361, 362, STORAGE_W - 23, 3, 21, 21);
        let selected = self.game.storage_selected;
        for slot in 0..STORAGE_GRID_SLOTS.min(self.game.storage.len()) {
            let (cx, cy) = storage_cell_pos(slot);
            let item = self.game.storage[slot].clone();
            let is_selected = selected == Some(slot) && item.unique_id != 0;
            let item = if item.unique_id == 0 { None } else { Some(item) };
            self.draw_item_cell(canvas, cx, cy, item, is_selected);
        }
    }

    // -----------------------------------------------------------------------
    // 交易（原版 `TradeDialog` Prguse/389 与 `GuestTradeDialog` Prguse/390）
    // -----------------------------------------------------------------------

    fn draw_trade_dialogs(&mut self, canvas: &mut Canvas<Window>) {
        // 自己：底图 + 名字 + 金币 + 确认/关闭按钮 + 10 格。
        let (dx, dy) = trade_origin();
        self.draw_image(canvas, "Prguse", 389, dx, dy, false);
        let name = self.game.name.clone();
        self.draw_centered(canvas, &name, dx + 20, dy + 10, 150, 14, 10, Color::WHITE);
        let gold = format_thousands(self.game.trade_gold as i64);
        self.draw_centered(canvas, &gold, dx + 35, dy + 123, 90, 15, 9, Color::WHITE);
        let locked = self.game.trade_locked;
        let (normal, hover) = if locked { (521, 521) } else { (520, 521) };
        self.draw_ui_button(canvas, "Title", normal, hover, 522, dx + 135, dy + 120, 48, 25);
        self.draw_ui_button(canvas, "Prguse2", 360, 361, 362, dx + TRADE_W - 23, dy + 3, 21, 21);
        for slot in 0..TRADE_SLOTS {
            let (cx, cy) = trade_cell_pos(slot);
            let item = self.game.trade_item(slot);
            let selected = item.as_ref()
                .map(|it| self.game.selected_item == Some(it.unique_id))
                .unwrap_or(false);
            self.draw_item_cell(canvas, dx + cx, dy + cy, item, selected);
        }

        // 对方：底图 + 名字 + 金币 + 只读 10 格（无确认/关闭按钮）。
        let (gx, gy) = guest_trade_origin();
        self.draw_image(canvas, "Prguse", 390, gx, gy, false);
        let guest = self.game.trade_partner.clone();
        self.draw_centered(canvas, &guest, gx, gy + 10, TRADE_W, 14, 10, Color::WHITE);
        let guest_gold = format_thousands(self.game.guest_gold as i64);
        self.draw_centered(canvas, &guest_gold, gx + 35, gy + 123, 90, 15, 9, Color::WHITE);
        for slot in 0..TRADE_SLOTS {
            let (cx, cy) = trade_cell_pos(slot);
            self.draw_item_cell(canvas, gx + cx, gy + cy, self.game.guest_item(slot), false);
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
        let buffs: Vec<String> = self.game.buffs.iter().map(|(_, label, _)| label.clone()).collect();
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

    /// 按服务端下发的物品定义拼出提示文本（名字 + 真实攻防魔道属性 + 穿戴需求）。
    /// 定义尚未下发（item_data 为空）时回退到实体包自带的名字，保证登录初期也有提示。
    pub(crate) fn item_tooltip_text(&self, item: &UserItemView) -> String {
        self.item_tooltip_text_with(item, false)
    }

    /// `hide_added` 对应原版 `CreateItemLabel(..., hideAdded: GameScene.HideAddedStoreStats)`：
    /// 商店下发 `HideAddedStats=true` 时不显示物品的附加/升级属性，基础定义属性照常显示。
    /// 当前 `UserItemView` 尚无 AddedStats 字段，因此只保留分层接口与测试覆盖。
    pub(crate) fn item_tooltip_text_with(&self, item: &UserItemView, hide_added: bool) -> String {
        let mut lines = vec![item.name.clone()];
        if let Some(def) = self.game.item_data.get(&item.item_index) {
            let mut attrs: Vec<String> = Vec::new();
            if def.max_dc > 0 || def.min_dc > 0 {
                attrs.push(if def.min_dc == def.max_dc {
                    format!("攻击 {}", def.max_dc)
                } else {
                    format!("攻击 {}-{}", def.min_dc, def.max_dc)
                });
            }
            if def.max_ac > 0 || def.min_ac > 0 {
                attrs.push(format!("防御 {}-{}", def.min_ac, def.max_ac));
            }
            if def.max_mac > 0 || def.min_mac > 0 {
                attrs.push(format!("魔防 {}-{}", def.min_mac, def.max_mac));
            }
            if def.max_mc > 0 || def.min_mc > 0 {
                attrs.push(format!("魔法 {}-{}", def.min_mc, def.max_mc));
            }
            if def.max_sc > 0 || def.min_sc > 0 {
                attrs.push(format!("道术 {}-{}", def.min_sc, def.max_sc));
            }
            if !attrs.is_empty() {
                lines.push(attrs.join("  "));
            }
            // 附加属性（强化/锻造加成）在 hide_added 时隐藏；当前 UserItemView 无此数据。
            let _ = hide_added;
            if def.required_level > 0 {
                lines.push(format!("需要等级 {}", def.required_level));
            }
            if def.required_class > 0 {
                let cls = match def.required_class {
                    1 => "战士", 2 => "法师", 3 => "道士", 4 => "弓手", 5 => "刺客", _ => "",
                };
                if !cls.is_empty() { lines.push(format!("需要职业 {cls}")); }
            }
        }
        lines.join("\n")
    }

    fn item_tooltip_at(&self, ix: i32, iy: i32) -> Option<String> {
        if self.game.storage_open && in_rect(ix, iy, 0, 0, STORAGE_W, STORAGE_H) {
            for slot in 0..STORAGE_GRID_SLOTS.min(self.game.storage.len()) {
                let (cx, cy) = storage_cell_pos(slot);
                if in_rect(ix, iy, cx, cy, 36, 32) {
                    let item = &self.game.storage[slot];
                    if item.unique_id != 0 {
                        return Some(self.item_tooltip_text(item));
                    }
                }
            }
            return None;
        }
        if let Some(dialog) = &self.game.npc_dialog {
            let (_, _, _, total_height) = npc_big_button_layout(&dialog.lines);
            if dialog.goods_open && in_rect(ix, iy, 0, total_height, 244, 334) {
                let gy = iy - total_height;
                let (list, start) = if dialog.sub_open {
                    (&dialog.sub_goods, dialog.sub_start)
                } else {
                    (&dialog.display_goods, dialog.goods_start)
                };
                for row in 0..8usize {
                    if in_rect(ix, gy, 10, 34 + row as i32 * 33, 205, 32) {
                        if let Some(&goods_index) = list.get(start + row) {
                            if let Some(item) = dialog.goods.get(goods_index) {
                                return Some(self.item_tooltip_text_with(item, dialog.hide_added_stats));
                            }
                        }
                    }
                }
            }
        }
        if self.show_character && self.char_page == 0 {
            for slot in 0..14usize {
                let (sx, sy) = EQUIP_SLOTS[slot];
                if in_rect(ix, iy, CHAR_PAGE_X + sx, CHAR_PAGE_Y + sy, 36, 32) {
                    if let Some(it) = self.game.equipment.get(slot).and_then(|e| e.as_ref()) {
                        return Some(self.item_tooltip_text(&it.1));
                    }
                }
            }
        }
        if self.show_bag {
            let (bx, by) = self.inventory_origin();
            let page = self.inventory_page();
            for i in 0..40usize {
                let (cx, cy) = inventory_cell_pos((i % 8) as i32, (i / 8) as i32);
                if in_rect(ix, iy, bx + cx, by + cy, 36, 32) {
                    if let Some(it) = self.inventory_item(inventory_page_slot(page, i)) {
                        return Some(self.item_tooltip_text(it));
                    }
                }
            }
        }
        if self.show_belt {
            for i in 0..6usize {
                let (cx, cy) = self.belt_cell_origin(i);
                if in_rect(ix, iy, cx, cy, 32, 32) {
                    if let Some(it) = self.inventory_item(i) {
                        return Some(self.item_tooltip_text(it));
                    }
                }
            }
        }
        None
    }

    fn draw_tooltip(&mut self, canvas: &mut Canvas<Window>, text: &str) {
        let lines: Vec<&str> = text.split('\n').collect();
        let line_h = 15i32;
        let mut w = 0i32;
        for line in &lines {
            let (tw, _) = self.text_metrics(line, 12, Color::WHITE);
            w = w.max(tw);
        }
        let h = (line_h * lines.len() as i32).max(line_h) + 8;
        let mut x = self.mouse.0 as i32 + 14;
        let mut y = self.mouse.1 as i32 + 12;
        if x + w + 12 > W - 2 { x = W - w - 14; }
        if y + h > H - 2 { y = H - h - 2; }
        if x < 2 { x = 2; }
        if y < 2 { y = 2; }
        self.ui_fill(canvas, x, y, w + 12, h, Color::RGBA(10, 10, 10, 235));
        self.ui_stroke(canvas, x, y, w + 12, h, Color::RGB(210, 190, 140));
        for (i, line) in lines.iter().enumerate() {
            let colour = if i == 0 { Color::RGB(255, 235, 150) } else { Color::WHITE };
            self.draw_text(canvas, line, x + 5, y + 2 + i as i32 * line_h, 12, colour);
        }
    }

    /// 鼠标是否悬停在 NPC 对话的 `[MONSTER/NPC/ITEM]` 富链接上。
    /// 返回 `(anchor_x, anchor_y, 多行提示文本, 可选图标库与帧)`。
    pub(crate) fn npc_link_tooltip_at(
        &mut self, ix: i32, iy: i32,
    ) -> Option<(i32, i32, String, Option<(String, u16)>)> {
        let dialog = self.game.npc_dialog.clone()?;
        let tokens = self.npc_layout_tokens(&dialog.lines, dialog.scroll);
        let token = tokens.iter().find(|t| t.link.is_some()
            && Rect::new(t.x, t.y, t.w.max(1) as u32, 18).contains((ix, iy)))?;
        let link = token.link.as_ref()?;
        let (title, lines, image) = self.npc_link_tooltip(link);
        let mut text = title;
        for line in lines {
            text.push('\n');
            text.push_str(&line);
        }
        Some((token.x + 20, token.y + 20, text, image))
    }

    /// 原版 `NPCDialog.ShowTooltip`：棕底金边面板，图标在左上，标题黄、属性白。
    fn draw_npc_link_tooltip(
        &mut self, canvas: &mut Canvas<Window>, ax: i32, ay: i32,
        text: &str, image: Option<(String, u16)>,
    ) {
        let lines: Vec<&str> = text.split('\n').collect();
        let line_h = 14i32;
        let (img_w, img_h) = image.as_ref()
            .map(|(lib, idx)| self.gfx.true_size(lib, *idx as usize))
            .unwrap_or((0, 0));
        let text_x = ax + 10 + if img_w > 0 { img_w + 10 } else { 0 };
        let mut text_w = 0i32;
        for line in &lines {
            let (tw, _) = self.text_metrics(line, 11, Color::WHITE);
            text_w = text_w.max(tw);
        }
        let w = (text_x - ax).max(10) + text_w + 10;
        let h = (line_h * lines.len() as i32 + 10).max(img_h + 20);
        let (mut x, mut y) = (ax, ay);
        if x + w > W - 2 { x = W - w - 2; }
        if y + h > H - 2 { y = H - h - 2; }
        if x < 2 { x = 2; }
        if y < 2 { y = 2; }
        self.ui_fill(canvas, x, y, w, h, Color::RGBA(80, 60, 40, 240));
        self.ui_stroke(canvas, x, y, w, h, Color::RGB(120, 100, 80));
        if let Some((lib, idx)) = image {
            if img_w > 0 && img_h > 0 {
                self.draw_image(canvas, &lib, idx as usize, x + 10, y + 10, false);
            }
        }
        let tx = x + 10 + if img_w > 0 { img_w + 10 } else { 0 };
        for (i, line) in lines.iter().enumerate() {
            let colour = if i == 0 { Color::RGB(255, 235, 80) } else { Color::WHITE };
            self.draw_text(canvas, line, tx, y + 5 + i as i32 * line_h, 11, colour);
        }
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
        if self.game.trade_active {
            self.draw_trade_dialogs(canvas);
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
        self.draw_panel_layer(canvas);
        if self.game.storage_open {
            self.draw_storage_dialog(canvas);
        }
        if let Some((ax, ay, text, image)) = self.npc_link_tooltip_at(
            self.mouse.0 as i32, self.mouse.1 as i32,
        ) {
            self.draw_npc_link_tooltip(canvas, ax, ay, &text, image);
        } else if let Some(name) = self.item_tooltip_at(self.mouse.0 as i32, self.mouse.1 as i32) {
            self.draw_tooltip(canvas, &name);
        }
    }

    // -----------------------------------------------------------------------
    // 游戏内点击
    // -----------------------------------------------------------------------

    /// 光标是否落在当前打开的任何界面控件上（含技能栏、面板、聊天框、小地图、主界面栏）。
    /// 用于按住鼠标移动时判断“鼠标在界面还是地图上”，与原版 `MouseControl` 语义一致。
    pub(crate) fn mouse_over_ui(&self, ix: i32, iy: i32) -> bool {
        if self.game.storage_open && in_rect(ix, iy, 0, 0, STORAGE_W, STORAGE_H) {
            return true;
        }
        if self.panel_mouse_over(ix, iy) { return true; }
        if self.show_option {
            let (ox, oy) = option_origin();
            if in_rect(ix, iy, ox, oy, OPTION_W, OPTION_H) { return true; }
        }
        if self.show_menu {
            let (mx, my) = menu_origin();
            if in_rect(ix, iy, mx, my, MENU_W, MENU_H) { return true; }
        }
        if self.game.trade_active {
            let (dx, dy) = trade_origin();
            if in_rect(ix, iy, dx, dy, TRADE_W, TRADE_H) { return true; }
            let (gx, gy) = guest_trade_origin();
            if in_rect(ix, iy, gx, gy, TRADE_W, TRADE_H) { return true; }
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
        if self.show_bag {
            let (bx, by) = self.inventory_origin();
            if in_rect(ix, iy, bx, by, 316, 236) { return true; }
        }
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
        let modal_open = self.confirm_box.is_some()
            || self.input_box.is_some()
            || self.amount_box.is_some();
        if modal_open || self.game.npc_dialog.is_some()
            || self.game.storage_open || self.mouse_over_ui(ix, iy)
        {
            self.game_click_btn_inner(x, y, button, double);
            return true;
        }
        if button == 2 {
            self.game.selected_item = None;
        } else if button == 0 && self.game.selected_item.is_some() {
            self.drop_selected_item();
            return true;
        }
        self.world_click(ix, iy)
    }

    /// 仓储面板点击：先选背包物品再点仓储空格存入，先选仓储物品再点背包空格取回。
    /// 返回 `true` 表示点击落在仓储面板内并被消费。
    fn storage_click(&mut self, ix: i32, iy: i32, left: bool, right: bool) -> bool {
        if in_rect(ix, iy, STORAGE_W - 23, 3, 21, 21) && left {
            self.game.storage_open = false;
            self.game.storage_selected = None;
            return true;
        }
        if !in_rect(ix, iy, 0, 0, STORAGE_W, STORAGE_H) {
            return false;
        }
        for slot in 0..STORAGE_GRID_SLOTS.min(self.game.storage.len()) {
            let (cx, cy) = storage_cell_pos(slot);
            if !in_rect(ix, iy, cx, cy, 36, 32) {
                continue;
            }
            let has_item = self.game.storage[slot].unique_id != 0;
            if right {
                self.game.storage_selected = None;
            } else if left && !has_item {
                let bag_from = self.game.selected_item.and_then(|uid| {
                    self.game.inventory.iter().position(|it| it.unique_id == uid)
                });
                if let Some(from) = bag_from {
                    self.send(ClientMessage::StoreItem {
                        from: from as i32, to: slot as i32,
                    });
                }
                self.game.storage_selected = None;
            } else if left && has_item {
                self.game.storage_selected = if self.game.storage_selected == Some(slot) {
                    None
                } else {
                    Some(slot)
                };
                self.game.selected_item = None;
            }
            return true;
        }
        true
    }

    /// 原版 `MirItemCell.MoveItem` + `CMain.Shift` 拆分：
    /// 左键先选中源格，再点目标格 → 同模板可堆叠发 `C.MergeItem`、否则发 `C.MoveItem`；
    /// Shift+左键堆叠打开 `MirAmountBox` 拆分；右键/双击使用或穿戴。
    fn handle_inventory_cell(&mut self, slot: usize, left: bool, right: bool, double: bool) {
        let inv = protocol::ids::grid_type::INVENTORY;
        let item = self.inventory_item(slot).cloned();
        if right || double {
            if let Some(item) = item {
                self.use_or_equip_item(&item);
            }
            return;
        }
        if !left { return; }
        if self.shift_down {
            if let Some(item) = item.filter(|i| i.count > 1) {
                self.open_amount_box("拆分数量：", item.image, (item.count - 1) as u32, 1,
                    AmountAction::SplitItem {
                        grid: inv, unique_id: item.unique_id, max: item.count as u32,
                    });
            } else {
                self.game.selected_item = None;
            }
            return;
        }
        if let Some(selected_uid) = self.game.selected_item {
            if item.as_ref().map(|i| i.unique_id) == Some(selected_uid) {
                self.game.selected_item = None;
                return;
            }
            if let Some(from) = self.game.inventory.iter()
                .position(|v| v.unique_id == selected_uid)
            {
                let src = self.game.inventory[from].clone();
                let stack_size = self.game.item_data.get(&src.item_index)
                    .map(|i| i.stack_size.max(1)).unwrap_or(1);
                if let Some(dst) = &item {
                    if dst.item_index == src.item_index && dst.count < stack_size {
                        self.send(ClientMessage::MergeItem {
                            grid_from: inv, grid_to: inv,
                            id_from: selected_uid, id_to: dst.unique_id,
                        });
                        self.game.selected_item = None;
                        return;
                    }
                }
                self.send(ClientMessage::MoveItem {
                    grid: inv, from: from as i32, to: slot as i32,
                });
                self.game.selected_item = None;
                return;
            }
        }
        self.game.selected_item = item.map(|i| i.unique_id);
    }

    /// 原版 `GameScene.OnMouseDown`：已选中背包物品时左键点地图 → 弹出丢弃确认/数量框。
    fn drop_selected_item(&mut self) {
        let Some(uid) = self.game.selected_item else { return };
        let Some(item) = self.game.inventory.iter().find(|v| v.unique_id == uid).cloned() else {
            self.game.selected_item = None;
            return;
        };
        if item.count <= 1 {
            let name = if item.name.is_empty() { "物品".to_string() } else { item.name.clone() };
            self.open_confirm(&format!("确定要丢弃 {name} 吗？"),
                ConfirmAction::DropSingle { unique_id: uid });
        } else {
            self.open_amount_box("丢弃数量：", item.image, item.count as u32, 1,
                AmountAction::DropItem { unique_id: uid, max: item.count as u32 });
        }
    }

    fn game_click_btn_inner(&mut self, x: f32, y: f32, button: u8, double: bool) {
        let (ix, iy) = (x as i32, y as i32);
        let left = button == 0;
        let right = button == 2;

        // -1. 大地图 / 帮助 / 社交面板与通用输入框（最上层）。
        if self.panel_click(ix, iy, left, right) { return; }

        // -0.5 账号仓储面板（原版 StorageDialog）。
        if self.game.storage_open && self.storage_click(ix, iy, left, right) {
            return;
        }

        // 0. NPC 对话框 / 商品 / 出售修理面板（原版 NPCDialog / NPCGoodsDialog / NPCDropDialog）。
        if self.game.npc_dialog.is_some() && self.npc_click(ix, iy, double, left) {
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
                    if self.ui_scale == pct { return; }
                    self.ui_scale = pct;
                    // C# `MainDialogs.ApplyWindowScale`：切换窗口缩放的当下立即 Settings.Save()。
                    self.save_client_config();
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
                        2 => self.toggle_panel("help"),
                        3 => self.push_hint("按键设置暂未开放"),
                        4 => self.push_hint("排行榜暂未开放"),
                        5 => self.push_hint("宠物系统暂未开放"),
                        6 => self.push_hint("坐骑系统暂未开放"),
                        7 => self.push_hint("钓鱼系统暂未开放"),
                        8 => self.toggle_panel("friend"),
                        9 => self.toggle_panel("mentor"),
                        10 => self.toggle_panel("relationship"),
                        11 => self.toggle_panel("group"),
                        12 => self.toggle_panel("guild"),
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

        // 1.5 交易窗口（原版 TradeDialog/GuestTradeDialog：先选背包物品再点交易格放入，
        // 右键交易格取回；确认按钮切换锁定，金币标签输入金额，关闭按钮取消交易）。
        if self.game.trade_active {
            let (dx, dy) = trade_origin();
            if in_rect(ix, iy, dx, dy, TRADE_W, TRADE_H) {
                if in_rect(ix, iy, dx + TRADE_W - 23, dy + 3, 21, 21) {
                    self.send(ClientMessage::TradeCancel);
                    self.game.end_trade();
                    self.push_hint("已取消交易");
                    return;
                }
                if in_rect(ix, iy, dx + 135, dy + 120, 48, 25) {
                    let locked = !self.game.trade_locked;
                    self.game.trade_locked = locked;
                    self.send(ClientMessage::TradeConfirm { locked });
                    return;
                }
                if in_rect(ix, iy, dx + 35, dy + 123, 90, 15) {
                    if self.game.gold > 0 {
                        let title = format!("输入交易金币（持有 {}）", self.game.gold);
                        self.open_input_box(&title, "", InputAction::TradeGold);
                    } else {
                        self.push_hint("没有可交易的金币");
                    }
                    return;
                }
                for slot in 0..TRADE_SLOTS {
                    let (cx, cy) = trade_cell_pos(slot);
                    if !in_rect(ix, iy, dx + cx, dy + cy, 36, 32) { continue; }
                    let item = self.game.trade_item(slot);
                    if right || (double && item.is_some()) {
                        if let Some(it) = item {
                            let to = self.game.inventory.len() as i32;
                            self.send(ClientMessage::RetrieveTradeItem { from: slot as i32, to });
                            if self.game.selected_item == Some(it.unique_id) {
                                self.game.selected_item = None;
                            }
                        }
                        return;
                    }
                    if !left { return; }
                    // 原版 `MirItemCell`（`To Trade`）：交易栏内左键换位/合并；
                    // 背包中已选中物品：放入本格（被占用则找首个空格）。
                    if let Some(uid) = self.game.selected_item {
                        if let Some(from) = self.game.trade_items.iter()
                            .position(|v| v.as_ref().map(|i| i.unique_id) == Some(uid))
                        {
                            if item.as_ref().map(|i| i.unique_id) == Some(uid) {
                                self.game.selected_item = None;
                                return;
                            }
                            let trade = protocol::ids::grid_type::TRADE;
                            let src = self.game.trade_items[from].clone().unwrap_or_default();
                            let stack_size = self.game.item_data.get(&src.item_index)
                                .map(|i| i.stack_size.max(1)).unwrap_or(1);
                            let merge = item.as_ref().map(|dst| {
                                dst.item_index == src.item_index && dst.count < stack_size
                            }).unwrap_or(false);
                            if merge {
                                self.send(ClientMessage::MergeItem {
                                    grid_from: trade, grid_to: trade,
                                    id_from: uid, id_to: item.as_ref().unwrap().unique_id,
                                });
                            } else {
                                self.send(ClientMessage::MoveItem {
                                    grid: trade, from: from as i32, to: slot as i32,
                                });
                            }
                            self.game.selected_item = None;
                            return;
                        }
                        if let Some(from) = self.game.inventory.iter().position(|v| v.unique_id == uid) {
                            let target = if item.is_none() {
                                Some(slot)
                            } else {
                                self.game.first_free_trade_slot()
                            };
                            if let Some(to) = target {
                                self.send(ClientMessage::DepositTradeItem { from: from as i32, to: to as i32 });
                            } else {
                                self.push_hint("交易栏已满");
                            }
                            return;
                        }
                    }
                    if let Some(it) = item {
                        self.game.selected_item = if self.game.selected_item == Some(it.unique_id) {
                            None
                        } else {
                            Some(it.unique_id)
                        };
                    }
                    return;
                }
                return;
            }
            let (gx, gy) = guest_trade_origin();
            if in_rect(ix, iy, gx, gy, TRADE_W, TRADE_H) {
                return;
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
                                let equipped = self.game.equipment.get(slot)
                                    .and_then(|e| e.as_ref()).map(|(_, item)| item.unique_id);
                                if let Some(unique_id) = equipped {
                                    self.send(ClientMessage::RemoveItem { grid: 0, unique_id, to: slot as i32 });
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
            let (bx, by) = self.inventory_origin();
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
                    // 原版 InventoryDialog.cs:119：先排序，再全量刷新同步客户端槽位。
                    self.send(ClientMessage::SortInventory);
                    self.send(ClientMessage::RefreshInventory);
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
                        let slot = inventory_page_slot(page, i);
                        let item = self.inventory_item(slot).cloned();
                        if self.game.storage_open && left {
                            if let Some(from) = self.game.storage_selected {
                                if item.is_none() {
                                    self.send(ClientMessage::TakeBackItem {
                                        from: from as i32, to: slot as i32,
                                    });
                                    self.game.storage_selected = None;
                                    return;
                                }
                            }
                            if item.is_some() {
                                self.game.storage_selected = None;
                            }
                        }
                        if let Some(item) = item {
                            if self.game.npc_dialog.as_ref().map(|d| d.drop_open).unwrap_or(false) {
                                self.npc_drop_pick(item.unique_id);
                                return;
                            }
                            if right && self.game.trade_active && !double {
                                if let Some(to) = self.game.first_free_trade_slot() {
                                    if let Some(from) = self.game.inventory.iter()
                                        .position(|v| v.unique_id == item.unique_id)
                                    {
                                        self.send(ClientMessage::DepositTradeItem {
                                            from: from as i32, to: to as i32,
                                        });
                                    }
                                } else {
                                    self.push_hint("交易栏已满");
                                }
                                return;
                            }
                        }
                        self.handle_inventory_cell(slot, left, right, double);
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
                        if let Some(item) = self.inventory_item(i).cloned() {
                            if self.game.npc_dialog.as_ref().map(|d| d.drop_open).unwrap_or(false) {
                                self.npc_drop_pick(item.unique_id);
                                return;
                            }
                        }
                        self.handle_inventory_cell(i, left, right, double);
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
                self.toggle_panel("mail");
            } else if in_rect(ix, iy, MINIMAP_X + 25, footer_y, 20, 20) {
                self.toggle_panel("bigmap");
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
            if in_rect(ix, iy, 165 + i * 16, by + 37, 16, 17) {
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
                if self.game.trade_active {
                    self.push_hint("你正在交易中");
                } else {
                    self.send(ClientMessage::TradeRequest);
                }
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
            self.send(ClientMessage::EquipItem { grid: 0, unique_id: item.unique_id, to: slot as i32 });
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
        // 守卫是中立怪，和 C# 一样点击不会锁定攻击。
        let target = self.game.monsters.iter()
            .filter(|(_, m)| !rustcrystal_common::data::is_guard_ai(m.ai)
                && (m.x - wx).abs() <= 2 && (m.y - wy).abs() <= 2)
            .min_by_key(|(_, m)| (m.x - wx).abs() + (m.y - wy).abs())
            .map(|(id, m)| (*id, m.x, m.y));
        if let Some((id, mx, my)) = target {
            self.attack_target(id, mx, my);
            return true;
        }
        false
    }
}

// ---------------------------------------------------------------------------
// 大地图 / 帮助 / 社交面板（原版 BigMapDialog / HelpDialog / FriendDialog /
// GroupDialog / MentorDialog / RelationshipDialog / GuildDialog / MirInputBox）
// ---------------------------------------------------------------------------

/// 大地图 `Title/820`（760x500）居中。
const BIGMAP_W: i32 = 760;
const BIGMAP_H: i32 = 500;
/// 帮助 `Prguse/920`（536x509）居中；共 42 页。
pub(crate) const HELP_PAGES: usize = 45;
const HELP_W: i32 = 536;
const HELP_H: i32 = 509;
/// 好友 `Title/199`（264x272）、备注 `Title/209`（196x166）。
const FRIEND_W: i32 = 264;
const FRIEND_H: i32 = 272;
/// 组队 `Prguse/120`（232x249）、师徒 `Prguse/170`（244x207）。
const GROUP_W: i32 = 232;
const GROUP_H: i32 = 249;
const MENTOR_W: i32 = 244;
const MENTOR_H: i32 = 207;
/// 婚姻 `Prguse/583`（284x194）、行会 `Prguse/180`（590x432）。
const REL_W: i32 = 284;
const REL_H: i32 = 194;
const GUILD_W: i32 = 590;
const GUILD_H: i32 = 432;
/// 通用输入框 `Prguse/660`（288x156）、消息框 `Prguse/360`（456x190）。
const INPUT_W: i32 = 288;
const INPUT_H: i32 = 156;
const MESSAGE_W: i32 = 456;
const MESSAGE_H: i32 = 190;
/// 邮件列表 `Title/670`（312x444），撰写/读信 `Title/671|672|675`（236x300）。
const MAIL_W: i32 = 312;
const MAIL_H: i32 = 444;
const MAIL_LETTER_W: i32 = 236;
const MAIL_LETTER_H: i32 = 300;

// 服务端下发数据查看窗口（纵切扩展）
const GAMEDATA_W: i32 = 560;
const GAMEDATA_H: i32 = 420;
const GAMEDATA_ROWS: usize = 18;

pub(crate) fn gamedata_origin() -> (i32, i32) { ((W - GAMEDATA_W) / 2, (H - GAMEDATA_H) / 2) }

pub(crate) fn mail_origin() -> (i32, i32) { (W - MAIL_W - 150, 5) }
pub(crate) fn mail_letter_origin() -> (i32, i32) { (100, 100) }

pub(crate) fn bigmap_origin() -> (i32, i32) { ((W - BIGMAP_W) / 2, (H - BIGMAP_H) / 2) }
pub(crate) fn help_origin() -> (i32, i32) { ((W - HELP_W) / 2, (H - HELP_H) / 2) }
pub(crate) fn friend_origin() -> (i32, i32) { ((W - FRIEND_W) / 2, (H - FRIEND_H) / 2) }
pub(crate) fn group_origin() -> (i32, i32) { ((W - GROUP_W) / 2, (H - GROUP_H) / 2) }
pub(crate) fn mentor_origin() -> (i32, i32) { ((W - MENTOR_W) / 2, (H - MENTOR_H) / 2) }
pub(crate) fn rel_origin() -> (i32, i32) { ((W - REL_W) / 2, (H - REL_H) / 2) }
pub(crate) fn guild_origin() -> (i32, i32) { ((W - GUILD_W) / 2, (H - GUILD_H) / 2) }
pub(crate) fn input_origin() -> (i32, i32) { ((W - INPUT_W) / 2, (H - INPUT_H) / 2) }
pub(crate) fn message_origin() -> (i32, i32) { ((W - MESSAGE_W) / 2, (H - MESSAGE_H) / 2) }

/// 42 页帮助标题（顺序与 `HelpDialog.LoadImagePages` 一致）。
pub(crate) const HELP_TITLES: [&str; HELP_PAGES] = [
    "快捷键信息", "快捷键信息", "聊天快捷键",
    "移动", "攻击", "拾取", "生命", "技能", "技能", "魔法", "聊天", "组队",
    "持久", "购买", "出售", "修理", "交易", "查看",
    "属性", "属性", "属性", "属性", "属性", "属性",
    "任务", "任务", "任务", "任务", "坐骑", "坐骑", "钓鱼", "宝石",
    "英雄", "英雄", "英雄", "英雄", "英雄",
    "行会增益", "行会增益", "行会增益",
    "觉醒", "觉醒", "觉醒", "觉醒", "觉醒",
];
/// 前三页快捷键图表（本客户端实际绑定，布局同 `ShortcutInfoPage`）。
pub(crate) fn help_shortcuts(page: usize) -> Vec<(&'static str, &'static str)> {
    let rows: Vec<(&str, &str)> = match page {
        0 => vec![
            ("Esc", "退出游戏"), ("B", "打开/关闭背包"), ("C", "打开/关闭人物面板"),
            ("N", "打开/关闭技能页"), ("F1-F8", "施放技能栏 1"),
            ("Ctrl + F1-F8", "施放技能栏 2"), ("H", "打开/关闭帮助"),
            ("F", "打开/关闭好友"), ("P", "打开/关闭组队"),
            ("L", "打开/关闭婚姻"), ("G", "打开/关闭行会"),
            ("T", "打开/关闭师徒"), ("V", "打开/关闭大地图"),
            ("R", "显示/隐藏技能栏"), ("F12 / O", "打开/关闭系统设置"),
            ("Z", "打开/关闭腰带(Z)"), ("1-8", "施放当前栏技能"),
            ("Ctrl + H", "切换攻击模式"), ("Ctrl + A", "切换宠物模式"),
        ],
        1 => vec![
            ("鼠标左键按住", "朝光标方向行走"), ("鼠标右键按住", "朝光标方向奔跑"),
            ("Space", "普通攻击"), ("滚轮", "滚动聊天 / 大地图列表"),
            ("B(大地图按钮)", "显示区域地图"), ("~ + F1-F8", "~ 技能模式第二栏"),
            ("Ctrl + F1-F8", "Ctrl 技能模式第二栏"), ("Esc", "逐层关闭窗口"),
            ("D", "打开/关闭服务端数据窗口（怪物/物品/刷怪点）"),
        ],
        _ => vec![
            ("/(名字)", "向其他人发送私聊"), ("!(文字)", "向附近玩家喊话"),
            ("!~(文字)", "行会聊天"), ("@createguild", "申请创建行会"),
        ],
    };
    rows
}

/// NPC 名按 `_` 分段，末段原名、前面段加括号（原版 `BigMapDialog` 规则）。
pub(crate) fn format_npc_name(name: &str) -> String {
    let parts: Vec<&str> = name.split('_').collect();
    if parts.len() <= 1 { return name.to_string(); }
    let mut out = String::new();
    for part in &parts[..parts.len() - 1] {
        out.push('(');
        out.push_str(part);
        out.push(')');
    }
    out.push_str(parts[parts.len() - 1]);
    out
}

impl App {
    /// 当前地图的大地图记录（克隆，避免绘制时长时间借用 self）。
    pub(crate) fn big_map_current(&self) -> Option<MapRecordView> {
        let index = if self.big_map_target > 0 { self.big_map_target } else { self.game.map_index };
        self.big_map_records.get(&index).cloned()
    }

    /// 大地图视口：返回 (屏幕 x, y, 宽, 高, 地图宽, 地图高)。
    pub(crate) fn big_map_viewport(&mut self) -> (i32, i32, i32, i32, i32, i32) {
        let (dx, dy) = bigmap_origin();
        let record = self.big_map_current();
        let frame = record.as_ref().map(|r| r.big_map as usize)
            .unwrap_or(self.game.big_map as usize);
        let (iw0, ih0) = self.gfx.true_size("MMap", frame);
        // 图库帧缺失时退化成完整视口，避免只画出 1x1 的角落。
        let (iw, ih) = if iw0 <= 0 || ih0 <= 0 { (568, 380) } else { (iw0, ih0) };
        let record = self.big_map_current();
        let (map_w, map_h) = record.map(|r| (r.width.max(1), r.height.max(1)))
            .unwrap_or_else(|| (self.game.map_width.max(1), self.game.map_height.max(1)));
        let scale = (568.0 / iw as f64).min(380.0 / ih as f64);
        let dw = (iw as f64 * scale) as i32;
        let dh = (ih as f64 * scale) as i32;
        (dx + 14 + (568 - dw) / 2, dy + 52 + (380 - dh) / 2, dw, dh, map_w, map_h)
    }

    /// 屏幕坐标 -> 地图坐标（原版 `BigMapDialog` 的 ScaleX/ScaleY 换算）。
    pub(crate) fn big_map_coord(&mut self, ix: i32, iy: i32) -> Option<(i32, i32)> {
        let (vx, vy, dw, dh, map_w, map_h) = self.big_map_viewport();
        if !in_rect(ix, iy, vx, vy, dw, dh) { return None; }
        Some((((ix - vx) as i64 * map_w as i64 / dw.max(1) as i64) as i32,
              ((iy - vy) as i64 * map_h as i64 / dh.max(1) as i64) as i32))
    }

    /// 滚轮优先滚动大地图 NPC 列表，返回 true 表示已消费滚轮。
    pub(crate) fn scroll_big_map(&mut self, delta: i32) -> bool {
        if !self.show_big_map || self.big_map_world || delta == 0 { return false; }
        let (dx, dy) = bigmap_origin();
        let (ix, iy) = (self.mouse.0 as i32, self.mouse.1 as i32);
        if !in_rect(ix, iy, dx + 14, dy + 48, 720, 390) { return false; }
        let count = self.big_map_current().map(|r| r.npcs.len()).unwrap_or(0);
        let max_scroll = count.saturating_sub(18);
        if delta < 0 {
            self.big_map_scroll = (self.big_map_scroll + 1).min(max_scroll);
        } else {
            self.big_map_scroll = self.big_map_scroll.saturating_sub(1);
        }
        true
    }

    /// 所有新面板的命中区域（供 `mouse_over_ui` 复用）。
    pub(crate) fn panel_mouse_over(&self, ix: i32, iy: i32) -> bool {
        if self.confirm_box.is_some() {
            let (dx, dy) = message_origin();
            if in_rect(ix, iy, dx, dy, MESSAGE_W, MESSAGE_H) { return true; }
        }
        if self.input_box.is_some() {
            let (dx, dy) = input_origin();
            if in_rect(ix, iy, dx, dy, INPUT_W, INPUT_H) { return true; }
        }
        let rects: Vec<(bool, i32, i32, i32, i32)> = vec![
            (self.show_big_map, bigmap_origin().0, bigmap_origin().1, BIGMAP_W, BIGMAP_H),
            (self.show_help, help_origin().0, help_origin().1, HELP_W, HELP_H),
            (self.show_friend, friend_origin().0, friend_origin().1, FRIEND_W, FRIEND_H),
            (self.show_memo, (W - 196) / 2, (H - 166) / 2, 196, 166),
            (self.show_group, group_origin().0, group_origin().1, GROUP_W, GROUP_H),
            (self.show_mentor, mentor_origin().0, mentor_origin().1, MENTOR_W, MENTOR_H),
            (self.show_relationship, rel_origin().0, rel_origin().1, REL_W, REL_H),
            (self.show_guild, guild_origin().0, guild_origin().1, GUILD_W, GUILD_H),
            (self.show_mail_compose || self.mail_read.is_some(),
             mail_letter_origin().0, mail_letter_origin().1, MAIL_LETTER_W, MAIL_LETTER_H),
            (self.show_mail, mail_origin().0, mail_origin().1, MAIL_W, MAIL_H),
            (self.show_game_data, gamedata_origin().0, gamedata_origin().1, GAMEDATA_W, GAMEDATA_H),
        ];
        for &(show, x, y, w, h) in &rects {
            if show && in_rect(ix, iy, x, y, w, h) { return true; }
        }
        false
    }

    /// 面板层统一绘制（在 NPC 对话框之上、tooltip 之下）。
    fn draw_panel_layer(&mut self, canvas: &mut Canvas<Window>) {
        if self.show_big_map { self.draw_big_map_dialog(canvas); }
        if self.show_help { self.draw_help_dialog(canvas); }
        if self.show_friend { self.draw_friend_dialog(canvas); }
        if self.show_memo { self.draw_memo_dialog(canvas); }
        if self.show_group { self.draw_group_dialog(canvas); }
        if self.show_mentor { self.draw_mentor_dialog(canvas); }
        if self.show_relationship { self.draw_relationship_dialog(canvas); }
        if self.show_guild { self.draw_guild_dialog(canvas); }
        if self.show_game_data { self.draw_gamedata_dialog(canvas); }
        if self.show_mail { self.draw_mail_dialog(canvas); }
        if self.show_mail_compose || self.mail_read.is_some() { self.draw_mail_letter(canvas); }
        if let Some(state) = self.input_box.clone() { self.draw_input_box(canvas, &state); }
        if let Some(state) = self.confirm_box.clone() { self.draw_message_box(canvas, &state); }
    }

    /// 大地图（原版 `BigMapDialog`）。
    fn draw_big_map_dialog(&mut self, canvas: &mut Canvas<Window>) {
        let (dx, dy) = bigmap_origin();
        self.draw_image(canvas, "Title", 820, dx, dy, false);
        let record = self.big_map_current();
        let frame = record.as_ref().map(|r| r.big_map as usize)
            .unwrap_or(self.game.big_map as usize);
        let title = record.as_ref().map(|r| r.title.clone())
            .unwrap_or_else(|| self.game.map_title.clone());
        self.draw_centered(canvas, &title, dx + 19, dy + 6, 699, 20, 10, Color::WHITE);
        self.draw_ui_button(canvas, "Prguse2", 360, 361, 362, dx + 735, dy + 3, 24, 21);

        // 世界地图模式：显示整幅大陆图与地图链接图标（原版 `WorldMap.MakeButtons`）。
        if self.big_map_world {
            self.draw_image(canvas, "Prguse2", 1360, dx + 10, dy, false);
            self.draw_centered(canvas, "世界地图", dx + 19, dy + 6, 699, 20, 10, Color::WHITE);
            let icons = self.world_map_icons.clone();
            if icons.is_empty() {
                self.draw_centered(canvas, "当前服务端未配置世界地图", dx + 40, dy + 220,
                                   660, 24, 10, Color::RGB(211, 211, 211));
            }
            for (i, icon) in icons.iter().enumerate() {
                let col = (i % 4) as i32;
                let row = (i / 4) as i32;
                let ix = dx + 30 + col * 178;
                let iy = dy + 60 + row * 58;
                // MapLinkIcon.Lib 缺失时以原版色块 + 标题文字回退（同传送点图标处理）。
                let active = icon.map_index == self.big_map_target;
                self.ui_fill(canvas, ix, iy, 168, 44, Color::RGBA(28, 34, 28, 210));
                self.ui_stroke(canvas, ix, iy, 168, 44,
                               if active { Color::RGB(210, 160, 90) } else { Color::RGB(90, 120, 90) });
                self.draw_centered(canvas, &icon.title, ix + 4, iy + 4, 160, 18, 10,
                                   if active { Color::RGB(255, 215, 0) } else { Color::WHITE });
                self.draw_centered(canvas, &format!("地图 {}", icon.map_index),
                                   ix + 4, iy + 23, 160, 16, 9, Color::RGB(170, 200, 170));
            }
            return;
        }

        let (vx, vy, dw, dh, map_w, map_h) = self.big_map_viewport();
        // 底图：MMap 帧按视口尺寸等比缩放（原版 ViewPort + ScaleX）。
        let frame_size = self.gfx.true_size("MMap", frame);
        self.draw_src(canvas, "MMap", frame,
                      (0, 0, frame_size.0, frame_size.1), (vx, vy, dw, dh));
        self.ui_stroke(canvas, vx, vy, dw, dh, Color::RGBA(120, 120, 120, 180));

        // 鼠标悬停时显示地图坐标（原版 CoordinateLabel）。
        let (mx, my) = (self.mouse.0 as i32, self.mouse.1 as i32);
        self.big_map_hover = self.big_map_coord(mx, my);
        if let Some((hx, hy)) = self.big_map_hover {
            self.draw_left_vcenter(canvas, &format!("[ {hx}, {hy} ]"),
                                   dx + 519, dy + 435, 120, 18, 9, Color::WHITE);
        }
        self.draw_big_map_dots(canvas, vx, vy, dw, dh, map_w, map_h, record.as_ref());

        // 传送点 / NPC 列表（最多 18 行，每行 140x25，行距 21）。
        let npcs = record.as_ref().map(|r| r.npcs.clone()).unwrap_or_default();
        let max_scroll = npcs.len().saturating_sub(18);
        if self.big_map_scroll > max_scroll { self.big_map_scroll = max_scroll; }
        for row in 0..18usize {
            let idx = self.big_map_scroll + row;
            let Some(npc) = npcs.get(idx) else { break };
            let ry = dy + 50 + row as i32 * 21;
            let selected = self.big_map_selected == Some(idx);
            if selected {
                self.ui_fill(canvas, dx + 590, ry, 140, 20, Color::RGBA(90, 70, 40, 140));
            }
            let colour = if selected { Color::RGB(210, 160, 90) } else { Color::WHITE };
            self.draw_left_vcenter(canvas, &format_npc_name(&npc.name),
                                   dx + 592, ry, 136, 20, 9, colour);
        }
        // 选中的 NPC 在视口里高亮标记。
        if let Some(idx) = self.big_map_selected {
            if let Some(npc) = npcs.get(idx) {
                let px = vx + (npc.x as i64 * dw as i64 / map_w.max(1) as i64) as i32;
                let py = vy + (npc.y as i64 * dh as i64 / map_h.max(1) as i64) as i32;
                self.ui_fill(canvas, px - 4, py - 4, 9, 9, Color::RGB(255, 215, 0));
                self.ui_stroke(canvas, px - 5, py - 5, 11, 11, Color::WHITE);
            }
        }

        // 滚动条（原版仅在 NPC 数 > 18 时显示）与上下按钮。
        self.draw_ui_button(canvas, "Prguse2", 197, 198, 199, dx + 739, dy + 48, 12, 12);
        self.draw_ui_button(canvas, "Prguse2", 207, 208, 209, dx + 739, dy + 417, 12, 12);
        if npcs.len() > 18 {
            let max_scroll = npcs.len() - 18;
            let bar_y = dy + 61 + (337 * self.big_map_scroll / max_scroll.max(1)) as i32;
            self.draw_image(canvas, "Prguse2", 205, dx + 739, bar_y, false);
            self.draw_image(canvas, "Prguse2", 206, dx + 739, bar_y, false);
        }

        // 搜索框与搜索按钮。
        self.ui_fill(canvas, dx + 59, dy + 468, 130, 18, Color::RGBA(10, 20, 10, 220));
        self.ui_stroke(canvas, dx + 59, dy + 468, 130, 18, Color::RGB(70, 130, 70));
        let search = if self.big_map_search.is_empty() {
            "搜索地图 / NPC".to_string()
        } else {
            self.big_map_search.clone()
        };
        self.draw_left_vcenter(canvas, &search, dx + 62, dy + 468, 126, 18, 9, Color::RGB(180, 220, 180));
        self.draw_ui_button(canvas, "Prguse2", 1340, 1341, 1342, dx + 23, dy + 464, 32, 30);
        self.draw_ui_button(canvas, "Title", 827, 828, 829, dx + 250, dy + 467, 80, 25);
        self.draw_ui_button(canvas, "Title", 824, 825, 826, dx + 400, dy + 467, 80, 25);
        self.draw_ui_button(canvas, "Title", 821, 822, 823, dx + 638, dy + 432, 80, 25);
    }

    /// 大地图彩点：自己/队友蓝、其他玩家白、NPC 绿、怪红（同原版小地图规则）。
    fn draw_big_map_dots(&mut self, canvas: &mut Canvas<Window>,
                         vx: i32, vy: i32, dw: i32, dh: i32, map_w: i32, map_h: i32,
                         record: Option<&MapRecordView>) {
        let dot = |app: &Self, canvas: &mut Canvas<Window>, x: i32, y: i32, colour: Color| {
            let px = vx + (x as i64 * dw as i64 / map_w.max(1) as i64) as i32;
            let py = vy + (y as i64 * dh as i64 / map_h.max(1) as i64) as i32;
            if in_rect(px, py, vx, vy, dw, dh) { app.ui_fill(canvas, px - 1, py - 1, 3, 3, colour); }
        };
        if let Some(record) = record {
            for npc in &record.npcs {
                dot(self, canvas, npc.x, npc.y, Color::RGB(0, 230, 0));
            }
        }
        // 服务端下发的刷怪点：用小橙点标出怪物分布，只在查看当前地图时有意义。
        let current_file = self.game.map_file.clone();
        for s in &self.game.spawn_points {
            if s.map_file == current_file {
                dot(self, canvas, s.x, s.y, Color::RGB(200, 120, 30));
            }
        }
        for m in self.game.monsters.values() {
            dot(self, canvas, m.x, m.y, Color::RGB(230, 40, 40));
        }
        for p in self.game.others.values() {
            let teammate = self.group_members.iter().any(|n| n == &p.name);
            dot(self, canvas, p.x, p.y,
                if teammate { Color::RGB(60, 140, 255) } else { Color::RGB(235, 235, 235) });
        }
        // 自动寻路路径点（原版 `PathMarkers` / `MapControl.PathPreview`）。
        let path = self.auto_path.clone();
        for &(x, y) in &path {
            dot(self, canvas, x, y, Color::RGB(255, 215, 0));
        }
        dot(self, canvas, self.game.x, self.game.y, Color::RGB(60, 140, 255));
    }

    /// 帮助（原版 `HelpDialog`）。
    /// 服务端下发数据查看窗口：按当前页签列出怪物定义 / 物品定义 / 本图刷怪点。
    pub(crate) fn gamedata_rows(&self) -> Vec<String> {
        match self.game_data_tab {
            0 => {
                let mut rows: Vec<_> = self.game.monster_data.values().collect();
                rows.sort_by_key(|m| m.id);
                rows.into_iter().map(|m| format!(
                    "{:>5}  {:<14} Lv{:<4} HP{:<6} 图{:<5}",
                    m.id, m.name, m.level, m.max_hp, m.image)).collect()
            }
            1 => {
                let mut rows: Vec<_> = self.game.item_data.values().collect();
                rows.sort_by_key(|i| i.id);
                rows.into_iter().map(|i| format!(
                    "{:>5}  {:<14} 攻{}-{:<3} 防{}-{:<3} 需{:<3}",
                    i.id, i.name, i.min_dc, i.max_dc, i.min_ac, i.max_ac, i.required_level)).collect()
            }
            _ => {
                let mut rows = self.game.spawn_points.clone();
                rows.sort_by_key(|s| (s.x, s.y));
                rows.into_iter().map(|s| {
                    // C# `RespawnInfo.RespawnTicks != 0`：按全局波次补刷，忽略分钟间隔；
                    // 否则 Delay / RandomDelay 单位为分钟（0 随机=固定间隔）。
                    let interval = if s.respawn_ticks > 0 {
                        format!("波次{}", s.respawn_ticks)
                    } else if s.random_delay > 0 {
                        let lo = s.interval.saturating_sub(s.random_delay).max(1);
                        let hi = s.interval.saturating_add(s.random_delay).max(1);
                        format!("{lo}-{hi}分")
                    } else {
                        format!("{}分", s.interval.max(1))
                    };
                    let route = if s.route.is_empty() {
                        String::new()
                    } else {
                        format!(" 路线{}", s.route)
                    };
                    format!(
                        "图{:<4} ({:>4},{:>4}) 怪{:<5} ×{:<3} 间隔{}{}",
                        s.map_file, s.x, s.y, s.monster_id, s.count, interval, route)
                }).collect()
            }
        }
    }

    fn draw_gamedata_dialog(&mut self, canvas: &mut Canvas<Window>) {
        let (dx, dy) = gamedata_origin();
        self.ui_fill(canvas, dx, dy, GAMEDATA_W, GAMEDATA_H, Color::RGBA(18, 20, 24, 248));
        self.ui_stroke(canvas, dx, dy, GAMEDATA_W, GAMEDATA_H, Color::RGB(200, 180, 130));
        self.draw_centered(canvas, "服务端下发数据（按 D 开关）", dx, dy + 6, GAMEDATA_W, 20, 12,
                           Color::RGB(255, 230, 160));
        // 关闭按钮
        self.draw_ui_button(canvas, "Prguse2", 360, 361, 362, dx + GAMEDATA_W - 26, dy + 4, 22, 20);
        // 三个页签
        let tabs = ["怪物定义", "物品定义", "刷怪点"];
        for (i, label) in tabs.iter().enumerate() {
            let tx = dx + 8 + i as i32 * 108;
            let active = i as u8 == self.game_data_tab;
            self.ui_fill(canvas, tx, dy + 30, 104, 22,
                         if active { Color::RGB(90, 70, 40) } else { Color::RGB(40, 42, 48) });
            self.ui_stroke(canvas, tx, dy + 30, 104, 22, Color::RGB(150, 130, 90));
            self.draw_centered(canvas, label, tx, dy + 31, 104, 20, 10,
                               if active { Color::RGB(255, 235, 170) } else { Color::RGB(210, 210, 210) });
        }
        let rows = self.gamedata_rows();
        let header = match self.game_data_tab {
            0 => "  ID    名字            等级  血量   外观",
            1 => "  ID    名字            攻击      防御      需求",
            _ => " 地图   坐标            怪物  数量  间隔",
        };
        self.draw_left_vcenter(canvas, header, dx + 10, dy + 58, GAMEDATA_W - 20, 16, 9,
                               Color::RGB(180, 220, 255));
        let max_page = rows.len().saturating_sub(1) / GAMEDATA_ROWS;
        if self.game_data_page > max_page { self.game_data_page = max_page; }
        if rows.is_empty() {
            self.draw_centered(canvas, "暂无数据（进图后由服务端下发）", dx, dy + 180,
                               GAMEDATA_W, 20, 11, Color::RGB(200, 160, 120));
        } else {
            for (i, row) in rows.iter().skip(self.game_data_page * GAMEDATA_ROWS)
                .take(GAMEDATA_ROWS).enumerate() {
                self.draw_text(canvas, row, dx + 12, dy + 78 + i as i32 * 16, 9, Color::WHITE);
            }
        }
        self.draw_centered(canvas,
                           &format!("共 {} 条  第 {}/{} 页", rows.len(), self.game_data_page + 1, max_page + 1),
                           dx + 60, dy + GAMEDATA_H - 26, 300, 20, 10, Color::RGB(230, 230, 230));
        self.draw_ui_button(canvas, "Prguse2", 240, 241, 242, dx + GAMEDATA_W - 70, dy + GAMEDATA_H - 28, 20, 18);
        self.draw_ui_button(canvas, "Prguse2", 243, 244, 245, dx + GAMEDATA_W - 36, dy + GAMEDATA_H - 28, 20, 18);
    }

    fn draw_help_dialog(&mut self, canvas: &mut Canvas<Window>) {
        let (dx, dy) = help_origin();
        self.draw_image(canvas, "Prguse", 920, dx, dy, false);
        self.draw_image(canvas, "Title", 57, dx + 18, dy + 9, false);
        self.draw_ui_button(canvas, "Prguse2", 360, 361, 362, dx + 509, dy + 3, 24, 21);
        self.draw_ui_button(canvas, "Prguse2", 240, 241, 242, dx + 210, dy + 485, 16, 16);
        self.draw_ui_button(canvas, "Prguse2", 243, 244, 245, dx + 310, dy + 485, 16, 16);
        let page = self.help_page.min(HELP_PAGES - 1);
        self.draw_centered(canvas, &format!("{} / {}", page + 1, HELP_PAGES),
                           dx + 230, dy + 480, 80, 20, 9, Color::WHITE);
        self.draw_centered(canvas, &format!("{}. {}", page + 1, HELP_TITLES[page]),
                           dx + 135, dy + 4, 242, 30, 10, Color::WHITE);
        if page < 3 {
            self.draw_left_vcenter(canvas, "快捷键", dx + 13, dy + 75, 100, 22, 10, Color::WHITE);
            self.draw_left_vcenter(canvas, "说明", dx + 114, dy + 75, 200, 22, 10, Color::WHITE);
            for (i, (key, info)) in help_shortcuts(page).iter().enumerate() {
                let ry = dy + 107 + i as i32 * 20;
                self.draw_left_vcenter(canvas, key, dx + 18, ry, 95, 20, 9, Color::YELLOW);
                self.draw_left_vcenter(canvas, info, dx + 119, ry, 380, 20, 9, Color::WHITE);
            }
        } else {
            // 内容区域 (12,35)，图页标题下再向下 40（原版 HelpPage.DisplayImage）。
            self.draw_image(canvas, "Help", page - 3, dx + 12, dy + 75, false);
        }
    }
}


impl App {
    // -----------------------------------------------------------------------
    // 好友 / 备注
    // -----------------------------------------------------------------------
    fn draw_friend_dialog(&mut self, canvas: &mut Canvas<Window>) {
        let (dx, dy) = friend_origin();
        self.draw_image(canvas, "Title", 199, dx, dy, false);
        self.draw_image(canvas, "Title", 6, dx + 18, dy + 8, false);
        self.draw_ui_button(canvas, "Prguse2", 360, 361, 362, dx + 237, dy + 3, 24, 21);
        let (friend_tab, black_tab) = if self.friend_blacklist { (163, 166) } else { (164, 167) };
        self.draw_image(canvas, "Title", friend_tab, dx + 10, dy + 34, false);
        self.draw_image(canvas, "Title", black_tab, dx + 128, dy + 34, false);

        let list = self.friend_list();
        let max_page = self.friend_max_page();
        self.draw_centered(canvas, &format!("{} / {}", self.friend_page + 1, max_page + 1),
                           dx + 87, dy + 216, 83, 17, 9, Color::WHITE);
        self.draw_ui_button(canvas, "Prguse2", 240, 241, 242, dx + 70, dy + 218, 16, 16);
        self.draw_ui_button(canvas, "Prguse2", 243, 244, 245, dx + 171, dy + 218, 16, 16);
        for (i, friend) in list.iter().skip(self.friend_page * 12).take(12).enumerate() {
            let (rx, ry) = (dx + (i % 2) as i32 * 115 + 16, dy + 55 + (i as i32 / 2) * 22);
            if self.friend_selected == Some(friend.index) {
                self.ui_fill(canvas, rx, ry, 115, 17, Color::RGBA(120, 120, 120, 140));
            }
            let colour = if friend.online { Color::RGB(90, 220, 90) } else { Color::WHITE };
            self.draw_left_vcenter(canvas, &friend.name, rx + 2, ry, 111, 17, 9, colour);
        }
        self.draw_ui_button(canvas, "Prguse", 554, 555, 556, dx + 60, dy + 241, 28, 25);
        self.draw_ui_button(canvas, "Prguse", 557, 558, 559, dx + 88, dy + 241, 28, 25);
        self.draw_ui_button(canvas, "Prguse", 560, 561, 562, dx + 116, dy + 241, 28, 25);
        self.draw_ui_button(canvas, "Prguse", 563, 564, 565, dx + 144, dy + 241, 28, 25);
        self.draw_ui_button(canvas, "Prguse", 566, 567, 568, dx + 172, dy + 241, 28, 25);
    }

    fn draw_memo_dialog(&mut self, canvas: &mut Canvas<Window>) {
        let (dx, dy) = ((W - 196) / 2, (H - 166) / 2);
        self.draw_image(canvas, "Title", 209, dx, dy, false);
        self.draw_ui_button(canvas, "Prguse2", 360, 361, 362, dx + 168, dy + 3, 24, 21);
        let memo = self.friends.iter().find(|f| Some(f.index) == self.friend_selected)
            .map(|f| f.memo.clone()).unwrap_or_default();
        self.ui_fill(canvas, dx + 15, dy + 30, 165, 100, Color::RGBA(10, 20, 10, 200));
        self.ui_stroke(canvas, dx + 15, dy + 30, 165, 100, Color::RGB(70, 130, 70));
        if !memo.is_empty() {
            for (i, line) in memo.lines().take(7).enumerate() {
                self.draw_left_vcenter(canvas, line, dx + 18, dy + 32 + i as i32 * 14, 159, 14, 9, Color::WHITE);
            }
        }
        self.draw_ui_button(canvas, "Title", 382, 383, 384, dx + 30, dy + 133, 76, 25);
        self.draw_ui_button(canvas, "Title", 385, 386, 387, dx + 115, dy + 133, 76, 25);
    }

    // -----------------------------------------------------------------------
    // 组队
    // -----------------------------------------------------------------------
    fn draw_group_dialog(&mut self, canvas: &mut Canvas<Window>) {
        let (dx, dy) = group_origin();
        self.draw_image(canvas, "Prguse", 120, dx, dy, false);
        self.draw_image(canvas, "Title", 5, dx + 18, dy + 8, false);
        self.draw_ui_button(canvas, "Prguse2", 360, 361, 362, dx + 206, dy + 3, 24, 21);
        let names = if self.group_members.is_empty() {
            vec![self.game.name.clone()]
        } else {
            self.group_members.clone()
        };
        for (i, name) in names.iter().take(15).enumerate() {
            let (rx, ry) = if i == 0 {
                (dx + 16, dy + 33)
            } else {
                (dx + ((i as i32 + 1) % 2) * 100 + 16, dy + 55 + ((i as i32 - 1) / 2) * 20)
            };
            self.draw_left_vcenter(canvas, name, rx, ry, 100, 18, 9,
                                   if i == 0 { Color::RGB(90, 220, 90) } else { Color::WHITE });
        }
        let (n, h, p) = if self.group_allow { (117, 118, 119) } else { (114, 115, 116) };
        self.draw_ui_button(canvas, "Prguse", n, h, p, dx + 25, dy + 219, 28, 25);
        let (a0, a1, a2) = if names.len() <= 1 { (130, 131, 132) } else { (133, 134, 135) };
        self.draw_ui_button(canvas, "Title", a0, a1, a2, dx + 70, dy + 219, 60, 25);
        self.draw_ui_button(canvas, "Title", 136, 137, 138, dx + 140, dy + 219, 60, 25);
    }

    // -----------------------------------------------------------------------
    // 师徒
    // -----------------------------------------------------------------------
    fn draw_mentor_dialog(&mut self, canvas: &mut Canvas<Window>) {
        let (dx, dy) = mentor_origin();
        self.draw_image(canvas, "Prguse", 170, dx, dy, false);
        self.draw_image(canvas, "Title", 51, dx + 18, dy + 8, false);
        self.draw_ui_button(canvas, "Prguse2", 360, 361, 362, dx + 219, dy + 3, 24, 21);
        self.draw_left_vcenter(canvas, "师父", dx + 15, dy + 41, 80, 16, 9, Color::GRAY);
        self.draw_left_vcenter(canvas, "徒弟", dx + 15, dy + 94, 80, 16, 9, Color::GRAY);
        self.draw_left_vcenter(canvas, "徒弟经验", dx + 15, dy + 147, 80, 16, 9, Color::GRAY);
        if self.mentor_level > 0 {
            let i_am_mentor = self.game.level > self.mentor_level;
            let (mentor, student) = if i_am_mentor {
                (self.game.name.clone(), self.mentor_name.clone())
            } else {
                (self.mentor_name.clone(), self.game.name.clone())
            };
            self.draw_left_vcenter(canvas, &mentor, dx + 20, dy + 58, 100, 16, 10, Color::WHITE);
            self.draw_left_vcenter(canvas, &student, dx + 20, dy + 112, 100, 16, 10, Color::WHITE);
            self.draw_left_vcenter(canvas, &format!("{}", self.mentor_level), dx + 170, dy + 58, 60, 16, 10, Color::WHITE);
            self.draw_left_vcenter(canvas, &format!("{}", self.mentee_exp), dx + 20, dy + 163, 150, 16, 9, Color::YELLOW);
            if self.mentor_online {
                self.draw_left_vcenter(canvas, "在线", dx + 125, dy + 58, 40, 16, 9, Color::RGB(90, 220, 90));
                self.draw_left_vcenter(canvas, "在线", dx + 125, dy + 112, 40, 16, 9, Color::RGB(90, 220, 90));
            }
        }
        self.draw_ui_button(canvas, "Prguse", 114, 115, 116, dx + 30, dy + 178, 28, 25);
        self.draw_ui_button(canvas, "Title", 213, 214, 215, dx + 60, dy + 178, 76, 25);
        self.draw_ui_button(canvas, "Title", 216, 217, 218, dx + 135, dy + 178, 76, 25);
    }

    // -----------------------------------------------------------------------
    // 婚姻
    // -----------------------------------------------------------------------
    fn draw_relationship_dialog(&mut self, canvas: &mut Canvas<Window>) {
        let (dx, dy) = rel_origin();
        self.draw_image(canvas, "Prguse", 583, dx, dy, false);
        self.draw_image(canvas, "Title", 52, dx + 18, dy + 8, false);
        self.draw_ui_button(canvas, "Prguse2", 360, 361, 362, dx + 260, dy + 3, 24, 21);
        let married = !self.lover_name.is_empty();
        let date = if self.lover_date > 0 {
            crate::ui::format_unix_date(self.lover_date)
        } else {
            String::new()
        };
        let lines = if married {
            vec![
                format!("配偶：{}", self.lover_name),
                format!("结婚日期：{date}"),
                format!("结婚天数：{}", self.married_days),
                if self.lover_map.is_empty() {
                    "TA 不在线".to_string()
                } else {
                    format!("TA 所在：{}", self.lover_map)
                },
            ]
        } else {
            vec!["未结婚".to_string(), "结婚日期：".to_string(), "结婚天数：0".to_string(), "TA 不在线".to_string()]
        };
        for (i, line) in lines.iter().enumerate() {
            self.draw_left_vcenter(canvas, line, dx + 30, dy + 40 + i as i32 * 25,
                                   200, 24, 10, Color::RGB(211, 211, 211));
        }
        self.draw_ui_button(canvas, "Prguse", 600, 601, 602, dx + 85, dy + 164, 28, 25);
        self.draw_ui_button(canvas, "Prguse", 610, 611, 612, dx + 50, dy + 164, 28, 25);
        self.draw_ui_button(canvas, "Prguse", 616, 617, 618, dx + 120, dy + 164, 28, 25);
        self.draw_ui_button(canvas, "Prguse", 437, 438, 439, dx + 155, dy + 164, 28, 25);
        self.draw_ui_button(canvas, "Prguse", 566, 567, 568, dx + 190, dy + 164, 28, 25);
    }

    // -----------------------------------------------------------------------
    // 行会
    // -----------------------------------------------------------------------
    fn draw_guild_dialog(&mut self, canvas: &mut Canvas<Window>) {
        let (dx, dy) = guild_origin();
        self.draw_image(canvas, "Prguse", 180, dx, dy, false);
        self.draw_image(canvas, "Title", 25, dx + 18, dy + 9, false);
        self.draw_ui_button(canvas, "Prguse2", 360, 361, 362, dx + 565, dy + 4, 24, 21);
        self.draw_image(canvas, "Title", if self.guild_tab == 0 { 94 } else { 93 }, dx + 20, dy + 38, false);
        self.draw_image(canvas, "Title", if self.guild_tab == 1 { 100 } else { 99 }, dx + 91, dy + 38, false);
        self.draw_image(canvas, "Title", if self.guild_tab == 2 { 103 } else { 103 }, dx + 501, dy + 38, false);
        let st = self.guild_status.clone();
        match self.guild_tab {
            0 => {
                self.draw_image(canvas, "Prguse", 1852, dx + 13, dy + 61, false);
                self.draw_left_vcenter(canvas, &format!("行会：{}", st.guild_name),
                                       dx + 20, dy + 65, 300, 22, 10, Color::WHITE);
                let notice = self.guild_notice.clone();
                for (i, line) in notice.iter().take(16).enumerate() {
                    self.draw_left_vcenter(canvas, line, dx + 22, dy + 95 + i as i32 * 18,
                                           300, 18, 9, Color::RGB(211, 211, 211));
                }
                self.draw_ui_button(canvas, "Title", 200, 201, 202, dx + 250, dy + 396, 76, 25);
            }
            1 => {
                self.draw_image(canvas, "Prguse", 1852, dx + 13, dy + 61, false);
                let mut row = 0;
                for rank in self.guild_ranks.clone() {
                    if row >= 16 { break; }
                    self.draw_left_vcenter(canvas, &format!("【{}】", rank.name),
                                           dx + 20, dy + 65 + row * 18, 300, 18, 9, Color::YELLOW);
                    row += 1;
                    for member in rank.members {
                        if row >= 16 { break; }
                        let colour = if member.online { Color::RGB(90, 220, 90) } else { Color::WHITE };
                        self.draw_left_vcenter(canvas, &member.name,
                                               dx + 28, dy + 65 + row * 18, 280, 18, 9, colour);
                        row += 1;
                    }
                }
            }
            _ => {
                self.draw_image(canvas, "Prguse", 1850, dx + 365, dy + 62, false);
                let rows = [
                    format!("行会名称：{}", st.guild_name),
                    format!("我的职位：{}", st.guild_rank_name),
                    format!("行会等级：{}", st.level),
                    format!("行会经验：{} / {}", st.experience, st.max_experience),
                    format!("行会金币：{}", st.gold),
                    format!("成员：{} / {}", st.member_count, st.max_members),
                    format!("剩余点数：{}", st.spare_points),
                ];
                for (i, line) in rows.iter().enumerate() {
                    self.draw_left_vcenter(canvas, line, dx + 375, dy + 70 + i as i32 * 26,
                                           200, 24, 10, Color::WHITE);
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // 通用输入框 / 消息框
    // -----------------------------------------------------------------------
    pub(crate) fn draw_input_box(&mut self, canvas: &mut Canvas<Window>, state: &InputBoxState) {
        let (dx, dy) = input_origin();
        self.draw_image(canvas, "Prguse", 660, dx, dy, false);
        self.draw_left_vcenter(canvas, &state.title, dx + 25, dy + 25, 235, 40, 10, Color::WHITE);
        self.ui_fill(canvas, dx + 23, dy + 86, 240, 19, Color::RGBA(10, 20, 10, 220));
        self.ui_stroke(canvas, dx + 23, dy + 86, 240, 19, Color::RGB(60, 170, 60));
        self.draw_left_vcenter(canvas, &state.value, dx + 26, dy + 86, 234, 19, 10, Color::WHITE);
        self.draw_ui_button(canvas, "Title", 200, 201, 202, dx + 60, dy + 123, 76, 25);
        self.draw_ui_button(canvas, "Title", 203, 204, 205, dx + 160, dy + 123, 76, 25);
    }

    pub(crate) fn draw_message_box(&mut self, canvas: &mut Canvas<Window>, state: &ConfirmState) {
        let (dx, dy) = message_origin();
        self.draw_image(canvas, "Prguse", 360, dx, dy, false);
        self.draw_left_vcenter(canvas, &state.text, dx + 35, dy + 35, 390, 110, 10, Color::WHITE);
        if matches!(state.action, ConfirmAction::Notice) {
            // 原版 MirMessageBoxButtons.OK：单按钮，位置 (360,157)。
            self.draw_ui_button(canvas, "Title", 200, 201, 202, dx + 360, dy + 157, 76, 25);
        } else {
            self.draw_ui_button(canvas, "Title", 206, 207, 208, dx + 260, dy + 157, 76, 25);
            self.draw_ui_button(canvas, "Title", 210, 211, 212, dx + 360, dy + 157, 76, 25);
        }
    }

    /// 邮件列表（原版 `MailListDialog`，`Title/670` 312x444，右上偏左 150px）。
    fn draw_mail_dialog(&mut self, canvas: &mut Canvas<Window>) {
        let (dx, dy) = mail_origin();
        self.draw_image(canvas, "Title", 670, dx, dy, false);
        self.draw_image(canvas, "Title", 7, dx + 18, dy + 9, false);
        self.draw_centered(canvas, "类型", dx + 8, dy + 34, 37, 19, 9, Color::WHITE);
        self.draw_centered(canvas, "发件人", dx + 47, dy + 34, 132, 19, 9, Color::WHITE);
        self.draw_centered(canvas, "内容", dx + 181, dy + 34, 122, 19, 9, Color::WHITE);
        let mails = self.mails.clone();
        let start = self.mail_page * 10;
        for row in 0..10usize {
            let Some(mail) = mails.get(start + row) else { break };
            let ry = dy + 56 + row as i32 * 34;
            let selected = self.mail_selected == Some(mail.mail_id);
            if selected {
                self.ui_fill(canvas, dx + 8, ry, 295, 32, Color::RGBA(90, 70, 40, 140));
            }
            let colour = if selected { Color::RGB(210, 160, 90) }
                         else if mail.opened { Color::WHITE } else { Color::RGB(255, 220, 120) };
            let kind = if mail.gold > 0 || !mail.items.is_empty() { "包裹" } else { "信件" };
            self.draw_left_vcenter(canvas, kind, dx + 8, ry, 37, 30, 9, colour);
            self.draw_left_vcenter(canvas, &mail.sender_name, dx + 47, ry, 132, 30, 9, colour);
            let summary: String = mail.message.chars().take(11).collect();
            self.draw_left_vcenter(canvas, &summary, dx + 181, ry, 100, 30, 9, colour);
            let flag = if mail.locked { "锁" } else if mail.collected { "已领" }
                       else if !mail.opened { "新" } else { "" };
            self.draw_left_vcenter(canvas, flag, dx + 283, ry, 20, 30, 9,
                                   Color::RGB(200, 120, 90));
        }
        let pages = mails.len().max(1).div_ceil(10);
        self.draw_centered(canvas, &format!("{}/{}", self.mail_page + 1, pages),
                           dx + 120, dy + MAIL_H - 55, 67, 15, 9, Color::WHITE);
        self.draw_ui_button(canvas, "Prguse2", 240, 241, 242, dx + 102, dy + MAIL_H - 55, 16, 16);
        self.draw_ui_button(canvas, "Prguse2", 243, 244, 245, dx + 192, dy + MAIL_H - 55, 16, 16);
        // 发信 / 回复 / 阅读 / 删除（同原版底部按钮帧号与坐标）。
        self.draw_ui_button(canvas, "Prguse", 563, 564, 565, dx + 75, dy + 414, 28, 25);
        self.draw_ui_button(canvas, "Prguse", 569, 570, 571, dx + 102, dy + 414, 28, 25);
        self.draw_ui_button(canvas, "Prguse", 572, 573, 574, dx + 129, dy + 414, 28, 25);
        self.draw_ui_button(canvas, "Prguse", 557, 558, 559, dx + 156, dy + 414, 28, 25);
        self.draw_centered(canvas, &format!("邮费 {}", self.mail_cost),
                           dx + 190, dy + 414, 110, 25, 9, Color::RGB(211, 211, 211));
        self.draw_ui_button(canvas, "Prguse2", 360, 361, 362, dx + 288, dy + 3, 24, 21);
    }

    /// 撰写/读信窗口（原版 `Title/671` 写信、`Title/672` 读信、`Title/675` 包裹）。
    fn draw_mail_letter(&mut self, canvas: &mut Canvas<Window>) {
        let (dx, dy) = mail_letter_origin();
        let compose = self.show_mail_compose;
        let mail = self.mail_read.and_then(|id| self.mails.iter().find(|m| m.mail_id == id).cloned());
        let parcel = mail.as_ref().map(|m| m.gold > 0 || !m.items.is_empty()).unwrap_or(false);
        let frame = if compose { 671 } else if parcel { 675 } else { 672 };
        self.draw_image(canvas, "Title", frame, dx, dy, false);
        self.draw_ui_button(canvas, "Prguse2", 360, 361, 362, dx + 209, dy + 3, 24, 21);
        if compose {
            self.draw_left_vcenter(canvas, &format!("收件人：{}", self.mail_compose_to),
                                   dx + 15, dy + 35, 205, 18, 9, Color::WHITE);
        } else if let Some(mail) = &mail {
            self.draw_left_vcenter(canvas, &format!("发件人：{}", mail.sender_name),
                                   dx + 15, dy + 35, 205, 18, 9, Color::WHITE);
            self.draw_left_vcenter(canvas, &format_unix_date(mail.date_sent),
                                   dx + 15, dy + 56, 205, 18, 9, Color::RGB(211, 211, 211));
        }
        self.ui_fill(canvas, dx + 15, dy + 92, 202, 165, Color::RGBA(8, 14, 8, 190));
        self.ui_stroke(canvas, dx + 15, dy + 92, 202, 165, Color::RGB(70, 110, 70));
        let body = if compose { self.mail_compose_text.clone() }
                   else { mail.as_ref().map(|m| m.message.clone()).unwrap_or_default() };
        for (row, line) in body.chars().collect::<Vec<_>>().chunks(20).take(8).enumerate() {
            let text: String = line.iter().collect();
            self.draw_left_vcenter(canvas, &text, dx + 18, dy + 95 + row as i32 * 19,
                                   196, 18, 9, Color::WHITE);
        }
        if let Some(mail) = &mail {
            let extra = if mail.gold > 0 { format!("金币 {} / 物品 {} 件", mail.gold, mail.items.len()) }
                        else if !mail.items.is_empty() { format!("物品 {} 件", mail.items.len()) }
                        else { String::new() };
            if !extra.is_empty() {
                self.draw_left_vcenter(canvas, &extra, dx + 15, dy + 75, 205, 16, 9,
                                       Color::RGB(255, 215, 0));
            }
        }
        if compose {
            self.draw_ui_button(canvas, "Title", 607, 608, 609, dx + 30, dy + 265, 76, 25);
            self.draw_ui_button(canvas, "Title", 193, 194, 195, dx + 135, dy + 265, 76, 25);
        } else if let Some(mail) = &mail {
            if parcel {
                self.draw_ui_button(canvas, "Title", 607, 608, 609, dx + 30, dy + 265, 76, 25);
            }
            self.draw_ui_button(canvas, "Prguse", 557, 558, 559, dx + 135, dy + 265, 28, 25);
            self.draw_centered(canvas, if mail.locked { "解锁" } else { "锁定" },
                               dx + 170, dy + 265, 50, 25, 9, Color::WHITE);
        }
    }

    /// 邮件列表点击（同原版按钮坐标）。
    fn mail_click(&mut self, ix: i32, iy: i32) -> bool {
        let (dx, dy) = mail_origin();
        if in_rect(ix, iy, dx + 288, dy + 3, 24, 21) {
            self.show_mail = false;
            return true;
        }
        let max_page = self.mails.len().saturating_sub(1) / 10;
        if in_rect(ix, iy, dx + 102, dy + MAIL_H - 55, 16, 16) {
            self.mail_page = if self.mail_page == 0 { max_page } else { self.mail_page - 1 };
            self.mail_selected = None;
            return true;
        }
        if in_rect(ix, iy, dx + 192, dy + MAIL_H - 55, 16, 16) {
            self.mail_page = if self.mail_page >= max_page { 0 } else { self.mail_page + 1 };
            self.mail_selected = None;
            return true;
        }
        let mails = self.mails.clone();
        for row in 0..10usize {
            let Some(mail) = mails.get(self.mail_page * 10 + row) else { break };
            if in_rect(ix, iy, dx + 8, dy + 56 + row as i32 * 34, 295, 32) {
                self.mail_selected = Some(mail.mail_id);
                return true;
            }
        }
        if in_rect(ix, iy, dx + 75, dy + 414, 28, 25) {
            self.open_input_box("请输入收件人名称", "", InputAction::MailRecipient);
            return true;
        }
        if in_rect(ix, iy, dx + 102, dy + 414, 28, 25) {
            if let Some(mail) = self.selected_mail().cloned() {
                let title = format!("回复「{}」", mail.sender_name);
                self.open_input_box(&title, "", InputAction::MailBody(mail.sender_name));
            } else { self.push_hint("请先选择一封邮件"); }
            return true;
        }
        if in_rect(ix, iy, dx + 129, dy + 414, 28, 25) {
            if let Some(id) = self.mail_selected {
                self.mail_read = Some(id);
                self.show_mail_compose = false;
                self.send(ClientMessage::ReadMail { mail_id: id });
            } else { self.push_hint("请先选择一封邮件"); }
            return true;
        }
        if in_rect(ix, iy, dx + 156, dy + 414, 28, 25) {
            if let Some(mail) = self.selected_mail().cloned() {
                if mail.locked { self.push_hint("请先解除邮件锁定"); }
                else {
                    self.open_confirm("确定要删除这封邮件吗？", ConfirmAction::DeleteMail(mail.mail_id));
                }
            } else { self.push_hint("请先选择一封邮件"); }
            return true;
        }
        in_rect(ix, iy, dx, dy, MAIL_W, MAIL_H)
    }

    fn selected_mail(&self) -> Option<&MailView> {
        self.mail_selected.and_then(|id| self.mails.iter().find(|m| m.mail_id == id))
    }

    fn letter_mail(&self) -> Option<&MailView> {
        let id = self.mail_read.or(self.mail_selected)?;
        self.mails.iter().find(|m| m.mail_id == id)
    }

    /// 撰写/读信窗口点击。
    fn mail_letter_click(&mut self, ix: i32, iy: i32) -> bool {
        let (dx, dy) = mail_letter_origin();
        if in_rect(ix, iy, dx + 209, dy + 3, 24, 21) {
            self.show_mail_compose = false;
            self.mail_read = None;
            return true;
        }
        if self.show_mail_compose {
            if in_rect(ix, iy, dx + 15, dy + 92, 202, 165) {
                let to = self.mail_compose_to.clone();
                let body = self.mail_compose_text.clone();
                self.open_input_box("请输入邮件内容", &body, InputAction::MailBody(to));
                return true;
            }
            if in_rect(ix, iy, dx + 30, dy + 265, 76, 25) {
                if self.mail_compose_text.is_empty() {
                    let to = self.mail_compose_to.clone();
                    self.open_input_box("请输入邮件内容", "", InputAction::MailBody(to));
                } else {
                    self.send(ClientMessage::SendMail {
                        name: self.mail_compose_to.clone(),
                        message: self.mail_compose_text.clone(),
                        gold: 0,
                        items_idx: Vec::new(),
                        stamped: true,
                    });
                }
                return true;
            }
            if in_rect(ix, iy, dx + 135, dy + 265, 76, 25) {
                self.show_mail_compose = false;
                return true;
            }
            return in_rect(ix, iy, dx, dy, MAIL_LETTER_W, MAIL_LETTER_H);
        }
        let Some(mail) = self.letter_mail().cloned() else { return false };
        if in_rect(ix, iy, dx + 30, dy + 265, 76, 25) {
            self.open_confirm("确定要领取邮件附件吗？", ConfirmAction::CollectParcel(mail.mail_id));
            return true;
        }
        if in_rect(ix, iy, dx + 135, dy + 265, 28, 25) {
            self.open_confirm("确定要删除这封邮件吗？", ConfirmAction::DeleteMail(mail.mail_id));
            return true;
        }
        if in_rect(ix, iy, dx + 170, dy + 265, 50, 25) {
            self.send(ClientMessage::LockMail { mail_id: mail.mail_id, lock: !mail.locked });
            return true;
        }
        in_rect(ix, iy, dx, dy, MAIL_LETTER_W, MAIL_LETTER_H)
    }

    // -----------------------------------------------------------------------
    // 面板点击（最上层优先）
    // -----------------------------------------------------------------------
    pub(crate) fn panel_click(&mut self, ix: i32, iy: i32, left: bool, right: bool) -> bool {
        // 0. 购买数量框（原版 MirAmountBox）：模态，优先于 NPC / 背包。
        if self.amount_box.is_some() {
            let (dx, dy) = ((W - 204) / 2, (H - 109) / 2);
            if left {
                if in_rect(ix, iy, dx + 23, dy + 76, 76, 25) {
                    self.confirm_amount_box();
                } else if in_rect(ix, iy, dx + 110, dy + 76, 76, 25)
                    || in_rect(ix, iy, dx + 180, dy + 3, 24, 21)
                {
                    self.amount_box = None;
                    self.focus = InputFocus::None;
                } else if in_rect(ix, iy, dx + 58, dy + 43, 132, 19) {
                    self.focus = InputFocus::Amount;
                }
            }
            return true;
        }
        // 1. 确认框 / 输入框为模态层，优先吞掉所有点击。
        if let Some(state) = self.confirm_box.clone() {
            let (dx, dy) = message_origin();
            if matches!(state.action, ConfirmAction::Notice) {
                if in_rect(ix, iy, dx + 360, dy + 157, 76, 25) {
                    self.confirm_message_box(true);
                }
            } else if in_rect(ix, iy, dx + 260, dy + 157, 76, 25) {
                self.confirm_message_box(true);
            } else if in_rect(ix, iy, dx + 360, dy + 157, 76, 25) {
                self.confirm_message_box(false);
            }
            return true;
        }
        if self.input_box.is_some() {
            let (dx, dy) = input_origin();
            if in_rect(ix, iy, dx + 60, dy + 123, 76, 25) {
                self.confirm_input_box();
            } else if in_rect(ix, iy, dx + 160, dy + 123, 76, 25) {
                self.input_box = None;
                self.focus = InputFocus::None;
            } else if in_rect(ix, iy, dx + 23, dy + 86, 240, 19) {
                self.focus = InputFocus::InputBox;
            }
            return true;
        }
        // 1.5 邮件撰写/读信窗口与邮件列表在所有面板之上（绘制逆序）。
        let (lx, ly) = mail_letter_origin();
        if (self.show_mail_compose || self.mail_read.is_some())
            && in_rect(ix, iy, lx, ly, MAIL_LETTER_W, MAIL_LETTER_H) {
            return self.mail_letter_click(ix, iy);
        }
        let (mx, my) = mail_origin();
        if self.show_mail && in_rect(ix, iy, mx, my, MAIL_W, MAIL_H) {
            return self.mail_click(ix, iy);
        }
        // 2. 其余面板按绘制逆序（最上层优先）判定，只有点进面板矩形才处理。
        let panel_rects: [(bool, i32, i32, i32, i32, usize); 9] = [
            (self.show_game_data, gamedata_origin().0, gamedata_origin().1, GAMEDATA_W, GAMEDATA_H, 8),
            (self.show_guild, guild_origin().0, guild_origin().1, GUILD_W, GUILD_H, 7),
            (self.show_relationship, rel_origin().0, rel_origin().1, REL_W, REL_H, 6),
            (self.show_mentor, mentor_origin().0, mentor_origin().1, MENTOR_W, MENTOR_H, 5),
            (self.show_group, group_origin().0, group_origin().1, GROUP_W, GROUP_H, 4),
            (self.show_memo, (W - 196) / 2, (H - 166) / 2, 196, 166, 3),
            (self.show_friend, friend_origin().0, friend_origin().1, FRIEND_W, FRIEND_H, 2),
            (self.show_help, help_origin().0, help_origin().1, HELP_W, HELP_H, 1),
            (self.show_big_map, bigmap_origin().0, bigmap_origin().1, BIGMAP_W, BIGMAP_H, 0),
        ];
        for &(show, dx, dy, w, h, which) in &panel_rects {
            if !in_rect(ix, iy, dx, dy, w, h) { continue; }
            if !show { continue; }
            return match which {
                8 => self.gamedata_click(ix, iy),
                7 => self.guild_click(ix, iy),
                6 => self.relationship_click(ix, iy),
                5 => self.mentor_click(ix, iy),
                4 => self.group_click(ix, iy),
                3 => self.memo_click(ix, iy),
                2 => self.friend_click(ix, iy),
                1 => self.help_click(ix, iy),
                _ => {
                    let (bx, by) = bigmap_origin();
                    if in_rect(ix, iy, bx + 735, by + 3, 24, 21) {
                        self.show_big_map = false;
                        self.big_map_world = false;
                        self.big_map_hover = None;
                        true
                    } else if self.big_map_world {
                        let icons = self.world_map_icons.clone();
                        let mut clicked_icon = false;
                        for (i, icon) in icons.iter().enumerate() {
                            let col = (i % 4) as i32;
                            let row = (i / 4) as i32;
                            if !in_rect(ix, iy, bx + 30 + col * 178, by + 60 + row * 58, 168, 44) {
                                continue;
                            }
                            self.big_map_target = icon.map_index;
                            self.big_map_selected = None;
                            self.big_map_scroll = 0;
                            self.big_map_world = false;
                            self.request_map_record(icon.map_index);
                            self.push_hint(&format!("查看地图：{}", icon.title));
                            clicked_icon = true;
                            break;
                        }
                        // 点击世界地图空白处返回当前大地图（与点击图标切换互斥）。
                        if !clicked_icon {
                            self.big_map_world = false;
                        }
                        true
                    } else {
                        self.big_map_click(ix, iy, left, right)
                    }
                }
            };
        }
        false
    }

    pub(crate) fn gamedata_click(&mut self, ix: i32, iy: i32) -> bool {
        let (dx, dy) = gamedata_origin();
        if in_rect(ix, iy, dx + GAMEDATA_W - 26, dy + 4, 22, 20) {
            self.show_game_data = false;
        } else if in_rect(ix, iy, dx + 8, dy + 30, 104, 22) {
            self.game_data_tab = 0; self.game_data_page = 0;
        } else if in_rect(ix, iy, dx + 116, dy + 30, 104, 22) {
            self.game_data_tab = 1; self.game_data_page = 0;
        } else if in_rect(ix, iy, dx + 224, dy + 30, 104, 22) {
            self.game_data_tab = 2; self.game_data_page = 0;
        } else if in_rect(ix, iy, dx + GAMEDATA_W - 70, dy + GAMEDATA_H - 28, 20, 18) {
            self.game_data_page = self.game_data_page.saturating_sub(1);
        } else if in_rect(ix, iy, dx + GAMEDATA_W - 36, dy + GAMEDATA_H - 28, 20, 18) {
            let max_page = self.gamedata_rows().len().saturating_sub(1) / GAMEDATA_ROWS;
            self.game_data_page = (self.game_data_page + 1).min(max_page);
        }
        true
    }

    fn help_click(&mut self, ix: i32, iy: i32) -> bool {
        let (dx, dy) = help_origin();
        if in_rect(ix, iy, dx + 509, dy + 3, 24, 21) {
            self.show_help = false;
        } else if in_rect(ix, iy, dx + 210, dy + 485, 16, 16) {
            self.help_page = if self.help_page == 0 { HELP_PAGES - 1 } else { self.help_page - 1 };
        } else if in_rect(ix, iy, dx + 310, dy + 485, 16, 16) {
            self.help_page = (self.help_page + 1) % HELP_PAGES;
        }
        true
    }

    fn memo_click(&mut self, ix: i32, iy: i32) -> bool {
        let (dx, dy) = ((W - 196) / 2, (H - 166) / 2);
        if in_rect(ix, iy, dx + 168, dy + 3, 24, 21) || in_rect(ix, iy, dx + 115, dy + 133, 76, 25) {
            self.show_memo = false;
        } else if in_rect(ix, iy, dx + 30, dy + 133, 76, 25) {
            if let Some(index) = self.friend_selected {
                let memo = self.friends.iter().find(|f| f.index == index)
                    .map(|f| f.memo.clone()).unwrap_or_default();
                self.show_memo = false;
                self.open_input_box("请输入备注内容", &memo, InputAction::AddMemo(index));
            }
        }
        true
    }

    fn big_map_click(&mut self, ix: i32, iy: i32, left: bool, right: bool) -> bool {
        let (dx, dy) = bigmap_origin();
        let record = self.big_map_current();
        let npcs = record.map(|r| r.npcs.clone()).unwrap_or_default();
        // 搜索 / 世界地图 / 我的位置 / 传送到 NPC
        if in_rect(ix, iy, dx + 23, dy + 464, 32, 30) || in_rect(ix, iy, dx + 59, dy + 468, 130, 18) {
            let text = self.big_map_search.clone();
            self.open_input_box("搜索地图或 NPC 名称", &text, InputAction::BigMapSearch);
            return true;
        }
        if in_rect(ix, iy, dx + 250, dy + 467, 80, 25) {
            if !self.world_map_icons.is_empty() {
                self.big_map_world = true;
                self.big_map_hover = None;
            } else {
                self.push_hint("当前服务端未配置世界地图");
            }
            return true;
        }
        if in_rect(ix, iy, dx + 400, dy + 467, 80, 25) {
            self.big_map_selected = None;
            self.big_map_scroll = 0;
            self.big_map_target = self.game.map_index;
            self.request_map_record(self.game.map_index);
            self.push_hint("已定位到当前位置");
            return true;
        }
        if in_rect(ix, iy, dx + 638, dy + 432, 80, 25) {
            let Some(idx) = self.big_map_selected else {
                self.push_hint("请先选择一个 NPC");
                return true;
            };
            let Some(npc) = npcs.get(idx) else { return true };
            if !npc.can_teleport_to {
                self.push_hint("该 NPC 不支持传送");
                return true;
            }
            if self.big_map_target != self.game.map_index {
                self.push_hint("传送到 NPC 只能在当前地图进行");
                return true;
            }
            if self.game.gold < self.big_map_teleport_cost.max(0) as u32 {
                self.push_hint("金币不足，无法传送到该 NPC");
                return true;
            }
            let text = format!("传送到「{}」需要 {} 金币，是否继续？",
                               format_npc_name(&npc.name), self.big_map_teleport_cost);
            self.open_confirm(&text, ConfirmAction::TeleportToNpc(npc.object_id));
            return true;
        }
        let max_scroll = npcs.len().saturating_sub(18);
        if in_rect(ix, iy, dx + 739, dy + 48, 12, 12) {
            self.big_map_scroll = self.big_map_scroll.saturating_sub(1);
            return true;
        }
        if in_rect(ix, iy, dx + 739, dy + 417, 12, 12) {
            self.big_map_scroll = (self.big_map_scroll + 1).min(max_scroll);
            return true;
        }
        for row in 0..18usize {
            let idx = self.big_map_scroll + row;
            if idx >= npcs.len() { break; }
            if in_rect(ix, iy, dx + 590, dy + 50 + row as i32 * 21, 140, 21) {
                self.big_map_selected = if self.big_map_selected == Some(idx) { None } else { Some(idx) };
                return true;
            }
        }
        // 地图视口：左键本地 A* 自动寻路 / 右键传送戒指传送到坐标（原版 BigMapDialog.OnMouseClick）。
        if let Some((mx, my)) = self.big_map_coord(ix, iy) {
            if left {
                self.start_auto_path(mx, my);
            } else if right {
                if self.big_map_target > 0 && self.big_map_target != self.game.map_index {
                    self.push_hint("只能在本张地图上点右键传送");
                } else {
                    let text = format!("传送到坐标 [{mx}, {my}]？（需要传送戒指）");
                    self.open_confirm(&text, ConfirmAction::TeleportToCoord(mx, my));
                }
            }
            return true;
        }
        let _ = left;
        let _ = right;
        in_rect(ix, iy, dx, dy, BIGMAP_W, BIGMAP_H)
    }

    fn friend_click(&mut self, ix: i32, iy: i32) -> bool {
        let (dx, dy) = friend_origin();
        if in_rect(ix, iy, dx + 237, dy + 3, 24, 21) {
            self.show_friend = false;
            return true;
        }
        if in_rect(ix, iy, dx + 10, dy + 34, 124, 21) {
            self.friend_blacklist = false;
            self.friend_page = 0;
            self.friend_selected = None;
            return true;
        }
        if in_rect(ix, iy, dx + 128, dy + 34, 124, 21) {
            self.friend_blacklist = true;
            self.friend_page = 0;
            self.friend_selected = None;
            return true;
        }
        let max_page = self.friend_max_page();
        if in_rect(ix, iy, dx + 70, dy + 218, 16, 16) {
            self.friend_page = if self.friend_page == 0 { max_page } else { self.friend_page - 1 };
            return true;
        }
        if in_rect(ix, iy, dx + 171, dy + 218, 16, 16) {
            self.friend_page = if self.friend_page >= max_page { 0 } else { self.friend_page + 1 };
            return true;
        }
        let list = self.friend_list();
        for (i, friend) in list.iter().skip(self.friend_page * 12).take(12).enumerate() {
            let (rx, ry) = (dx + (i % 2) as i32 * 115 + 16, dy + 55 + (i as i32 / 2) * 22);
            if in_rect(ix, iy, rx, ry, 115, 17) {
                self.friend_selected = Some(friend.index);
                return true;
            }
        }
        const BTNS: [(i32, usize); 5] = [(60, 0), (88, 1), (116, 2), (144, 3), (172, 4)];
        for &(bx, kind) in &BTNS {
            if !in_rect(ix, iy, dx + bx, dy + 241, 28, 25) { continue; }
            let selected = self.friends.iter().find(|f| Some(f.index) == self.friend_selected).cloned();
            match kind {
                0 => self.open_input_box(
                    if self.friend_blacklist { "请输入要加入黑名单的玩家名" } else { "请输入好友名称" },
                    "", if self.friend_blacklist { InputAction::BlockFriend } else { InputAction::AddFriend }),
                1 => {
                    if let Some(f) = selected {
                        self.open_confirm(&format!("确定要删除「{}」吗？", f.name),
                                         ConfirmAction::RemoveFriend(f.index));
                    } else { self.push_hint("请先选择一位好友"); }
                }
                2 => {
                    if selected.is_some() { self.show_memo = true; }
                    else { self.push_hint("请先选择一位好友"); }
                }
                3 => {
                    if let Some(f) = selected {
                        self.show_mail = true;
                        let title = format!("给「{}」的邮件内容", f.name);
                        self.open_input_box(&title, "", InputAction::MailBody(f.name));
                    } else { self.push_hint("请先选择一位好友"); }
                }
                4 => {
                    if let Some(f) = selected {
                        if f.online {
                            self.chat_input = format!("/{} ", f.name);
                            self.focus = InputFocus::Chat;
                        } else { self.push_hint("该玩家当前不在线"); }
                    } else { self.push_hint("请先选择一位好友"); }
                }
                _ => {}
            }
            return true;
        }
        in_rect(ix, iy, dx, dy, FRIEND_W, FRIEND_H)
    }

    fn group_click(&mut self, ix: i32, iy: i32) -> bool {
        let (dx, dy) = group_origin();
        if in_rect(ix, iy, dx + 206, dy + 3, 24, 21) {
            self.show_group = false;
            return true;
        }
        if in_rect(ix, iy, dx + 25, dy + 219, 28, 25) {
            self.send(ClientMessage::SwitchGroup { allow: !self.group_allow });
            return true;
        }
        if in_rect(ix, iy, dx + 70, dy + 219, 60, 25) {
            self.open_input_box("请输入要邀请的玩家名", "", InputAction::AddMember);
            return true;
        }
        if in_rect(ix, iy, dx + 140, dy + 219, 60, 25) {
            self.open_input_box("请输入要移除的玩家名", "", InputAction::DelMember);
            return true;
        }
        in_rect(ix, iy, dx, dy, GROUP_W, GROUP_H)
    }

    fn mentor_click(&mut self, ix: i32, iy: i32) -> bool {
        let (dx, dy) = mentor_origin();
        if in_rect(ix, iy, dx + 219, dy + 3, 24, 21) {
            self.show_mentor = false;
            return true;
        }
        if in_rect(ix, iy, dx + 30, dy + 178, 28, 25) {
            self.send(ClientMessage::AllowMentor);
            return true;
        }
        if in_rect(ix, iy, dx + 60, dy + 178, 76, 25) {
            self.open_input_box("请输入师父/徒弟名称", "", InputAction::AddMentor);
            return true;
        }
        if in_rect(ix, iy, dx + 135, dy + 178, 76, 25) {
            self.open_confirm("确定要解除师徒关系吗？", ConfirmAction::CancelMentor);
            return true;
        }
        in_rect(ix, iy, dx, dy, MENTOR_W, MENTOR_H)
    }

    fn relationship_click(&mut self, ix: i32, iy: i32) -> bool {
        let (dx, dy) = rel_origin();
        if in_rect(ix, iy, dx + 260, dy + 3, 24, 21) {
            self.show_relationship = false;
            return true;
        }
        let buttons: [(i32, u8); 5] = [(85, 0), (50, 1), (120, 2), (155, 3), (190, 4)];
        for &(bx, kind) in &buttons {
            if !in_rect(ix, iy, dx + bx, dy + 164, 28, 25) { continue; }
            match kind {
                0 => self.open_input_box("请输入求婚对象名称", "", InputAction::MarriageRequest),
                1 => self.send(ClientMessage::ChangeMarriage),
                2 => self.open_confirm("确定要申请离婚吗？", ConfirmAction::Divorce),
                3 => {
                    self.show_mail = true;
                    if !self.lover_name.is_empty() {
                        let title = format!("给「{}」的邮件内容", self.lover_name);
                        self.open_input_box(&title, "", InputAction::MailBody(self.lover_name.clone()));
                    } else {
                        self.push_hint("当前没有配偶，已打开邮箱");
                    }
                }
                4
                    if !self.lover_name.is_empty() => {
                        self.chat_input = format!("/{} ", self.lover_name);
                        self.focus = InputFocus::Chat;
                    }
                _ => {}
            }
            return true;
        }
        in_rect(ix, iy, dx, dy, REL_W, REL_H)
    }

    fn guild_click(&mut self, ix: i32, iy: i32) -> bool {
        let (dx, dy) = guild_origin();
        if in_rect(ix, iy, dx + 565, dy + 4, 24, 21) {
            self.show_guild = false;
            return true;
        }
        if in_rect(ix, iy, dx + 20, dy + 38, 71, 21) { self.guild_tab = 0; return true; }
        if in_rect(ix, iy, dx + 91, dy + 38, 71, 21) { self.guild_tab = 1; return true; }
        if in_rect(ix, iy, dx + 501, dy + 38, 71, 21) { self.guild_tab = 2; return true; }
        if self.guild_tab == 0 && in_rect(ix, iy, dx + 250, dy + 396, 76, 25) {
            self.open_input_box("请输入新的一行行会公告", "", InputAction::EditNotice);
            return true;
        }
        in_rect(ix, iy, dx, dy, GUILD_W, GUILD_H)
    }
}

/// 把 Unix 秒时间戳格式化为 `YYYY-MM-DD`（无chrono依赖，仅用于婚姻日期展示）。
pub(crate) fn format_unix_date(secs: i64) -> String {
    if secs <= 0 { return String::new(); }
    let days = secs / 86_400;
    // 1970-01-01 起算，按 400 年周期内的闰年规则逐日推进（仅显示，精度足够）。
    let mut year = 1970i64;
    let mut remaining = days;
    loop {
        let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
        let len = if leap { 366 } else { 365 };
        if remaining < len { break; }
        remaining -= len;
        year += 1;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let months = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let mut month = 0usize;
    while month < 12 && remaining >= months[month] {
        remaining -= months[month];
        month += 1;
    }
    format!("{:04}-{:02}-{:02}", year, month + 1, remaining + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustcrystal_common::protocol::{GuildMemberView, MapNpcView, WorldMapIconView, WorldMapSetupView};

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
        app.game_click_btn((289 + 5) as f32, 3.0 + 5.0, 0, false);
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

        // 点击帮助（第 2 项 y=50）打开帮助面板且菜单保留
        let before = app.game.chat.len();
        app.game_click_btn((dx + 3 + 5) as f32, (dy + 50 + 5) as f32, 0, false);
        assert!(app.show_help, "帮助按钮应打开 HelpDialog");
        assert_eq!(app.game.chat.len(), before);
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

    // -----------------------------------------------------------------------
    // 大地图 / 帮助 / 社交面板
    // -----------------------------------------------------------------------
    fn panel_app() -> App {
        let mut app = App::new("127.0.0.1".into(), 7000, PathBuf::from("."), PathBuf::from("."));
        app.screen = Screen::Game;
        app.game.big_map = 1;
        app.game.map_index = 0;
        app.game.map_width = 600;
        app.game.map_height = 400;
        app.game.name = "测试侠".into();
        app
    }

    #[test]
    fn bigmap_origin_records_and_coordinate_scaling_match_original() {
        assert_eq!(bigmap_origin(), (132, 134));
        assert_eq!(help_origin(), (244, 129));
        assert_eq!(friend_origin(), (380, 248));
        assert_eq!(group_origin(), (396, 259));
        assert_eq!(mentor_origin(), (390, 280));
        assert_eq!(rel_origin(), (370, 287));
        assert_eq!(guild_origin(), (217, 168));
        assert_eq!(input_origin(), (368, 306));
        assert_eq!(message_origin(), (284, 289));
        assert_eq!(HELP_TITLES.len(), HELP_PAGES);
        assert_eq!(format_npc_name("比奇_铁匠_老王"), "(比奇)(铁匠)老王");
        assert_eq!(format_unix_date(0), "");
        assert_eq!(format_unix_date(86_400), "1970-01-02");

        let mut app = panel_app();
        let (vx, vy, dw, dh, mw, mh) = app.big_map_viewport();
        assert_eq!((vx, vy), (132 + 14, 134 + 52), "图库帧缺失时视口退回 568x380 左上角");
        assert_eq!((mw, mh), (600, 400));
        assert_eq!(app.big_map_coord(vx + dw / 2, vy + dh / 2), Some((300, 200)));
        assert_eq!(app.big_map_coord(vx - 5, vy - 5), None);
        assert!(dw > 0 && dh > 0);
    }

    #[test]
    fn bigmap_open_world_scroll_and_npc_selection() {
        let mut app = panel_app();
        let npcs: Vec<_> = (0..22).map(|i| MapNpcView {
            index: i, name: format!("地图_NPC{i}"), x: i * 10, y: i * 5,
            show_on_big_map: true, ..Default::default()
        }).collect();
        app.big_map_records.insert(0, MapRecordView {
            title: "比奇省".into(), width: 600, height: 400, big_map: 1,
            movements: Vec::new(), npcs,
        });
        app.world_map_icons = vec![WorldMapIconView {
            image_index: 0, title: "盟重省".into(), map_index: 3,
        }];
        app.toggle_panel("bigmap");
        assert!(app.show_big_map);
        let (dx, dy) = bigmap_origin();
        assert!(app.mouse_over_ui(dx + 100, dy + 100));
        // 世界地图按钮与返回：点图标切换地图，点空白处返回大地图
        app.game_click_btn((dx + 250 + 5) as f32, (dy + 467 + 5) as f32, 0, false);
        assert!(app.big_map_world);
        app.game_click_btn((dx + 30 + 5) as f32, (dy + 60 + 5) as f32, 0, false);
        assert!(!app.big_map_world);
        assert_eq!(app.big_map_target, 3);
        app.game_click_btn((dx + 250 + 5) as f32, (dy + 467 + 5) as f32, 0, false);
        assert!(app.big_map_world);
        app.game_click_btn((dx + 300) as f32, (dy + 200) as f32, 0, false);
        assert!(!app.big_map_world);
        // 恢复查看当前地图的 NPC 数据
        app.big_map_target = 0;
        // NPC 行点击选中/取消，滚动按钮与滚轮
        app.game_click_btn((dx + 600) as f32, (dy + 55) as f32, 0, false);
        assert_eq!(app.big_map_selected, Some(0));
        app.game_click_btn((dx + 600) as f32, (dy + 55) as f32, 0, false);
        assert_eq!(app.big_map_selected, None);
        app.game_click_btn((dx + 739 + 5) as f32, (dy + 417 + 5) as f32, 0, false);
        assert_eq!(app.big_map_scroll, 1);
        app.game_click_btn((dx + 739 + 5) as f32, (dy + 48 + 5) as f32, 0, false);
        assert_eq!(app.big_map_scroll, 0);
        app.mouse = ((dx + 600) as f32, (dy + 100) as f32);
        assert!(app.scroll_big_map(-1));
        assert_eq!(app.big_map_scroll, 1);
        assert!(app.scroll_big_map(1));
        assert_eq!(app.big_map_scroll, 0);
        // 我的位置按钮清空选中
        app.big_map_selected = Some(5);
        app.game_click_btn((dx + 400 + 5) as f32, (dy + 467 + 5) as f32, 0, false);
        assert_eq!(app.big_map_selected, None);
        // 关闭按钮
        app.game_click_btn((dx + 735 + 5) as f32, (dy + 3 + 5) as f32, 0, false);
        assert!(!app.show_big_map);
        assert_eq!(app.big_map_hover, None);
    }

    #[test]
    fn bigmap_search_and_map_click_use_input_and_coordinates() {
        let mut app = panel_app();
        app.toggle_panel("bigmap");
        let (dx, dy) = bigmap_origin();
        app.game_click_btn((dx + 23 + 5) as f32, (dy + 464 + 5) as f32, 0, false);
        assert!(matches!(app.input_box.as_ref().map(|b| &b.action), Some(InputAction::BigMapSearch)));
        assert_eq!(app.focus, InputFocus::InputBox);
        app.on_text("比奇");
        app.on_key(Keycode::Return, Mod::empty());
        assert_eq!(app.big_map_search, "比奇");
        assert!(app.input_box.is_none());
        // 地图视口左键给出坐标提示
        let (vx, vy, dw, dh, _, _) = app.big_map_viewport();
        let before = app.game.chat.len();
        app.game_click_btn((vx + dw / 2) as f32, (vy + dh / 2) as f32, 0, false);
        assert_eq!(app.game.chat.len(), before + 1);
        assert!(app.game.chat.last().unwrap().contains("寻路"));
    }

    #[test]
    fn help_pages_cycle_and_close_like_original() {
        let mut app = panel_app();
        app.toggle_panel("help");
        assert!(app.show_help);
        let (dx, dy) = help_origin();
        assert!(app.mouse_over_ui(dx + 20, dy + 20));
        assert_eq!(app.help_page, 0);
        // 上一页从 0 循环到最后一页
        app.game_click_btn((dx + 210 + 5) as f32, (dy + 485 + 5) as f32, 0, false);
        assert_eq!(app.help_page, HELP_PAGES - 1);
        app.game_click_btn((dx + 310 + 5) as f32, (dy + 485 + 5) as f32, 0, false);
        assert_eq!(app.help_page, 0);
        for _ in 0..5 { app.game_click_btn((dx + 310 + 5) as f32, (dy + 485 + 5) as f32, 0, false); }
        assert_eq!(app.help_page, 5);
        assert_eq!(HELP_TITLES[5], "拾取");
        assert_eq!(help_shortcuts(2).len(), 4);
        app.game_click_btn((dx + 509 + 5) as f32, (dy + 3 + 5) as f32, 0, false);
        assert!(!app.show_help);
    }

    #[test]
    fn friend_tabs_paging_selection_and_actions() {
        let mut app = panel_app();
        app.friends = (0..26).map(|i| FriendView {
            index: i, name: format!("好友{i}"), memo: String::new(),
            blocked: i % 3 == 0, online: i % 2 == 0,
        }).collect();
        app.toggle_panel("friend");
        assert!(app.show_friend);
        let (dx, dy) = friend_origin();
        assert!(app.mouse_over_ui(dx + 20, dy + 20));
        assert_eq!(app.friend_list().len(), 17);
        assert_eq!(app.friend_max_page(), 1);
        // 黑名单页签
        app.game_click_btn((dx + 128 + 10) as f32, (dy + 34 + 5) as f32, 0, false);
        assert!(app.friend_blacklist);
        assert_eq!(app.friend_list().len(), 9);
        // 回到好友页并翻页
        app.game_click_btn((dx + 10 + 10) as f32, (dy + 34 + 5) as f32, 0, false);
        app.game_click_btn((dx + 171 + 5) as f32, (dy + 218 + 5) as f32, 0, false);
        assert_eq!(app.friend_page, 1);
        app.game_click_btn((dx + 70 + 5) as f32, (dy + 218 + 5) as f32, 0, false);
        assert_eq!(app.friend_page, 0);
        // 选中第 1 行（好友 2，index=2，在线）
        app.game_click_btn((dx + 131 + 5) as f32, (dy + 55 + 5) as f32, 0, false);
        assert_eq!(app.friend_selected, Some(2));
        // 密语按钮填充聊天框
        app.game_click_btn((dx + 172 + 5) as f32, (dy + 241 + 5) as f32, 0, false);
        assert_eq!(app.chat_input, "/好友2 ");
        assert_eq!(app.focus, InputFocus::Chat);
        // 删除按钮弹确认框
        app.game_click_btn((dx + 88 + 5) as f32, (dy + 241 + 5) as f32, 0, false);
        assert!(matches!(app.confirm_box.as_ref().map(|c| &c.action),
                         Some(ConfirmAction::RemoveFriend(2))));
        let (cx, cy) = message_origin();
        app.game_click_btn((cx + 360 + 5) as f32, (cy + 157 + 5) as f32, 0, false);
        assert!(app.confirm_box.is_none());
        // 备注按钮打开备注框，OK 打开输入框
        app.game_click_btn((dx + 116 + 5) as f32, (dy + 241 + 5) as f32, 0, false);
        assert!(app.show_memo);
        let (mx, my) = ((W - 196) / 2, (H - 166) / 2);
        app.game_click_btn((mx + 30 + 5) as f32, (my + 133 + 5) as f32, 0, false);
        assert!(!app.show_memo);
        assert!(matches!(app.input_box.as_ref().map(|b| &b.action),
                         Some(InputAction::AddMemo(2))));
        app.on_text("一起打宝");
        app.on_key(Keycode::Return, Mod::empty());
        assert!(app.input_box.is_none());
        // 添加好友按钮
        app.game_click_btn((dx + 60 + 5) as f32, (dy + 241 + 5) as f32, 0, false);
        assert!(matches!(app.input_box.as_ref().map(|b| &b.action), Some(InputAction::AddFriend)));
        app.on_key(Keycode::Escape, Mod::empty());
    }

    #[test]
    fn group_mentor_relationship_and_guild_panels_open_and_click() {
        let mut app = panel_app();
        app.guild_status.guild_name = "天下会".into();
        app.guild_notice = vec!["欢迎加入".into()];
        app.guild_ranks.push(GuildRankView {
            name: "会长".into(), options: 255, index: 0,
            members: vec![GuildMemberView { name: "测试侠".into(), id: 1,
                                            last_login: 0, has_voted: false, online: true }],
        });
        for panel in ["group", "mentor", "relationship", "guild"] {
            app.toggle_panel(panel);
        }
        assert!(app.show_group && app.show_mentor && app.show_relationship && app.show_guild);
        assert!(app.mouse_over_ui(group_origin().0 + 5, group_origin().1 + 5));
        assert!(app.mouse_over_ui(mentor_origin().0 + 5, mentor_origin().1 + 5));
        assert!(app.mouse_over_ui(rel_origin().0 + 5, rel_origin().1 + 5));
        assert!(app.mouse_over_ui(guild_origin().0 + 5, guild_origin().1 + 5));
        // 行会页签切换（最上层）
        let (dx, dy) = guild_origin();
        app.game_click_btn((dx + 91 + 5) as f32, (dy + 38 + 5) as f32, 0, false);
        assert_eq!(app.guild_tab, 1);
        app.game_click_btn((dx + 501 + 5) as f32, (dy + 38 + 5) as f32, 0, false);
        assert_eq!(app.guild_tab, 2);
        app.game_click_btn((dx + 20 + 5) as f32, (dy + 38 + 5) as f32, 0, false);
        assert_eq!(app.guild_tab, 0);
        app.game_click_btn((dx + 250 + 5) as f32, (dy + 396 + 5) as f32, 0, false);
        assert!(matches!(app.input_box.as_ref().map(|b| &b.action), Some(InputAction::EditNotice)));
        app.confirm_input_box();
        // 关闭行会与其它重叠面板，只保留组队面板
        app.game_click_btn((dx + 565 + 5) as f32, (dy + 4 + 5) as f32, 0, false);
        assert!(!app.show_guild);
        app.show_mentor = false;
        app.show_relationship = false;
        let (gx, gy) = group_origin();
        app.game_click_btn((gx + 25 + 5) as f32, (gy + 219 + 5) as f32, 0, false);
        assert!(app.input_box.is_none());
        app.game_click_btn((gx + 70 + 5) as f32, (gy + 219 + 5) as f32, 0, false);
        assert!(matches!(app.input_box.as_ref().map(|b| &b.action), Some(InputAction::AddMember)));
        app.input_box = None;
        app.focus = InputFocus::None;
        app.show_relationship = true;
        let (rx, ry) = rel_origin();
        app.game_click_btn((rx + 120 + 5) as f32, (ry + 164 + 5) as f32, 0, false);
        assert!(matches!(app.confirm_box.as_ref().map(|c| &c.action),
                         Some(ConfirmAction::Divorce)));
    }

    #[test]
    fn hotkeys_open_panels_and_escape_closes_topmost() {
        let mut app = panel_app();
        let keys = [(Keycode::H, "help"), (Keycode::F, "friend"), (Keycode::P, "group"),
                    (Keycode::L, "relationship"), (Keycode::G, "guild"),
                    (Keycode::T, "mentor"), (Keycode::V, "bigmap")];
        for (key, panel) in keys {
            app.on_key(key, Mod::empty());
            let open = match panel {
                "help" => app.show_help, "friend" => app.show_friend,
                "group" => app.show_group, "relationship" => app.show_relationship,
                "guild" => app.show_guild, "mentor" => app.show_mentor,
                _ => app.show_big_map,
            };
            assert!(open, "快捷键 {key:?} 应打开 {panel}");
        }
        // 输入框最优先关闭
        app.open_input_box("测试", "", InputAction::AddFriend);
        assert!(!app.escape_pressed());
        assert!(app.input_box.is_none());
        assert!(app.show_big_map, "第一次 ESC 只关闭输入框");
        assert!(!app.escape_pressed());
        assert!(!app.show_big_map, "第二次 ESC 关闭大地图");
    }

    #[test]
    fn social_server_messages_update_panel_state() {
        let mut app = panel_app();
        app.handle_event(Ok(ServerMessage::FriendUpdate { friends: vec![FriendView {
            index: 2, name: "好友2".into(), memo: "备注".into(), blocked: false, online: true,
        }] }));
        assert_eq!(app.friends.len(), 1);
        assert_eq!(app.friend_max_page(), 0);
        app.handle_event(Ok(ServerMessage::SwitchGroup { allow: false }));
        assert!(!app.group_allow);
        app.handle_event(Ok(ServerMessage::AddMember { name: "队友".into() }));
        assert_eq!(app.group_members, vec!["队友".to_string()]);
        app.handle_event(Ok(ServerMessage::DeleteMember { name: "队友".into() }));
        assert!(app.group_members.is_empty());
        app.handle_event(Ok(ServerMessage::GroupInvite { name: "队长".into() }));
        assert!(matches!(app.confirm_box.as_ref().map(|c| &c.action),
                         Some(ConfirmAction::GroupInvite(true))));
        app.handle_event(Ok(ServerMessage::LoverUpdate {
            name: "伴侣".into(), date: 86_400, map_name: "比奇省".into(), married_days: 3,
        }));
        assert_eq!(app.lover_name, "伴侣");
        assert_eq!(app.married_days, 3);
        app.handle_event(Ok(ServerMessage::MentorUpdate {
            name: "师父".into(), level: 40, online: true, mentee_exp: 500,
        }));
        assert_eq!(app.mentor_level, 40);
        app.handle_event(Ok(ServerMessage::GuildStatus(GuildStatusView {
            guild_name: "天下会".into(), ..Default::default()
        })));
        assert_eq!(app.guild_status.guild_name, "天下会");
        app.handle_event(Ok(ServerMessage::GuildNoticeChange { notice: vec!["公告".into()] }));
        assert_eq!(app.guild_notice.len(), 1);
        app.handle_event(Ok(ServerMessage::GuildNameRequest));
        assert!(matches!(app.input_box.as_ref().map(|b| &b.action), Some(InputAction::GuildName)));
        app.handle_event(Ok(ServerMessage::NewMapInfo {
            map_index: 2,
            info: MapRecordView { title: "盟重省".into(), ..Default::default() },
        }));
        assert_eq!(app.big_map_records.get(&2).unwrap().title, "盟重省");
        app.handle_event(Ok(ServerMessage::WorldMapSetupInfo {
            setup: WorldMapSetupView::default(), teleport_to_npc_cost: 1000,
        }));
        assert_eq!(app.big_map_teleport_cost, 1000);
    }

    #[test]
    fn mail_messages_and_letter_clicks_drive_compose_read_and_confirm() {
        let mut app = panel_app();
        app.handle_event(Ok(ServerMessage::MailCost { cost: 100 }));
        assert_eq!(app.mail_cost, 100);
        let mail = MailView {
            mail_id: 9, sender_name: "老王".into(), message: "你好".into(),
            opened: false, locked: false, can_reply: true, collected: false,
            date_sent: 0, gold: 50, items: Vec::new(),
        };
        app.handle_event(Ok(ServerMessage::ReceiveMail { mails: vec![mail.clone()] }));
        assert_eq!(app.mails.len(), 1);
        app.toggle_panel("mail");
        assert!(app.show_mail);
        let (mx, my) = mail_origin();
        // 选中列表第 0 封并点“查看”进入读信
        app.game_click_btn((mx + 100) as f32, (my + 56 + 10) as f32, 0, false);
        assert_eq!(app.mail_selected, Some(9));
        app.game_click_btn((mx + 129 + 5) as f32, (my + 414 + 5) as f32, 0, false);
        assert_eq!(app.mail_read, Some(9));
        assert!(!app.show_mail_compose);
        // 读信窗口点“领取”弹出确认框
        let (lx, ly) = mail_letter_origin();
        app.game_click_btn((lx + 30 + 5) as f32, (ly + 265 + 5) as f32, 0, false);
        assert!(matches!(app.confirm_box.as_ref().map(|c| &c.action),
                         Some(ConfirmAction::CollectParcel(9))));
        app.confirm_message_box(true);
        assert!(app.confirm_box.is_none());
        // 收到 MailSendRequest 弹出收件人输入框，填写后进入撰写正文
        app.handle_event(Ok(ServerMessage::MailSendRequest));
        assert!(matches!(app.input_box.as_ref().map(|b| &b.action),
                         Some(InputAction::MailRecipient)));
        app.input_box.as_mut().unwrap().value = "收件人".into();
        app.confirm_input_box();
        assert_eq!(app.mail_compose_to, "收件人");
        assert!(app.show_mail_compose);
        app.open_input_box("请输入邮件内容", "正文", InputAction::MailBody("收件人".into()));
        app.confirm_input_box();
        assert_eq!(app.mail_compose_text, "正文");
        // 发送结果回包清理撰写状态
        app.handle_event(Ok(ServerMessage::MailSent { result: 0 }));
        assert!(!app.show_mail_compose);
        assert!(app.mail_compose_text.is_empty());
        // 锁定邮件后删除按钮提示，未锁定时弹确认框
        app.mail_read = None;
        app.mail_selected = Some(9);
        let mut locked = mail.clone();
        locked.locked = true;
        app.mails = vec![locked];
        app.game_click_btn((mx + 156 + 5) as f32, (my + 414 + 5) as f32, 0, false);
        assert!(app.confirm_box.is_none(), "锁定邮件不可删除");
        app.mails = vec![mail];
        app.game_click_btn((mx + 156 + 5) as f32, (my + 414 + 5) as f32, 0, false);
        assert!(matches!(app.confirm_box.as_ref().map(|c| &c.action),
                         Some(ConfirmAction::DeleteMail(9))));
    }

    #[test]
    fn bigmap_left_click_starts_path_and_right_click_confirms_coord_teleport() {
        let mut app = panel_app();
        app.game.grid = Some(Arc::new(rustcrystal_common::data::MapGrid {
            width: 20, height: 20, walkable: vec![true; 400], cells: Vec::new(),
        }));
        app.game.x = 0; app.game.y = 0;
        app.game.map_index = 0;
        app.big_map_target = 0;
        app.toggle_panel("bigmap");
        let (dx, dy) = bigmap_origin();
        // big_map_coord 把视口像素换算为地图格坐标；从视口左上点一个近格
        let (vx, vy, _, _, _, _) = app.big_map_viewport();
        let target = (3, 2);
        let (mw, mh) = (app.game.map_width.max(1), app.game.map_height.max(1));
        let (vw, vh) = {
            let (_, _, w, h, _, _) = app.big_map_viewport();
            (w, h)
        };
        let px = vx + target.0 * vw / mw;
        let py = vy + target.1 * vh / mh;
        let actual = app.big_map_coord(px, py).unwrap_or(target);
        assert!(app.mouse_over_ui(dx + 100, dy + 100));
        app.game_click_btn(px as f32, py as f32, 0, false);
        assert!(!app.auto_path.is_empty());
        assert_eq!(app.auto_path.last(), Some(&actual));
        // 右键：当前地图弹坐标传送确认框
        app.game_click_btn(px as f32, py as f32, 2, false);
        assert!(matches!(app.confirm_box.as_ref().map(|c| &c.action),
                         Some(ConfirmAction::TeleportToCoord(x, y)) if (*x, *y) == actual));
        // 查看其他地图时右键不弹确认框
        app.big_map_target = 3;
        app.confirm_box = None;
        app.game_click_btn(px as f32, py as f32, 2, false);
        assert!(app.confirm_box.is_none());
    }

    #[test]
    fn marriage_mentor_invites_and_teleport_confirm_use_yes_no_boxes() {
        let mut app = panel_app();
        app.handle_event(Ok(ServerMessage::MarriageRequest { name: "心上人".into() }));
        assert!(matches!(app.confirm_box.as_ref().map(|c| &c.action),
                         Some(ConfirmAction::MarriageInvite)));
        app.confirm_message_box(true);
        assert!(app.confirm_box.is_none());
        app.handle_event(Ok(ServerMessage::DivorceRequest { name: "心上人".into() }));
        assert!(matches!(app.confirm_box.as_ref().map(|c| &c.action),
                         Some(ConfirmAction::DivorceInvite)));
        app.confirm_message_box(false);
        assert!(app.confirm_box.is_none());
        app.handle_event(Ok(ServerMessage::MentorRequest { name: "小徒弟".into(), level: 12 }));
        assert!(matches!(app.confirm_box.as_ref().map(|c| &c.action),
                         Some(ConfirmAction::MentorInvite)));
        app.confirm_message_box(true);
        assert!(app.confirm_box.is_none());
        // 大地图传送按钮：未选 NPC 提示，选中可传送 NPC 后弹确认框
        app.game.big_map = 1;
        app.big_map_target = 0;
        app.game.gold = 5000;
        app.big_map_teleport_cost = 1000;
        app.big_map_records.insert(0, MapRecordView {
            title: "比奇省".into(), width: 600, height: 400, big_map: 1,
            movements: Vec::new(),
            npcs: vec![MapNpcView {
                index: 0, name: "传送员".into(), x: 10, y: 10,
                can_teleport_to: true, ..Default::default()
            }],
        });
        app.toggle_panel("bigmap");
        let (dx, dy) = bigmap_origin();
        app.game_click_btn((dx + 638 + 5) as f32, (dy + 432 + 5) as f32, 0, false);
        assert!(app.confirm_box.is_none());
        app.game_click_btn((dx + 600) as f32, (dy + 55) as f32, 0, false);
        assert_eq!(app.big_map_selected, Some(0));
        app.game_click_btn((dx + 638 + 5) as f32, (dy + 432 + 5) as f32, 0, false);
        assert!(matches!(app.confirm_box.as_ref().map(|c| &c.action),
                         Some(ConfirmAction::TeleportToNpc(0))));
    }

    #[test]
    fn trade_dialogs_layout_and_click_interactions() {
        let mut app = panel_app();
        // 面板位置与 5x2 格布局（列优先 slot = 2*x + y）。
        assert_eq!(trade_origin(), (298, 418));
        assert_eq!(guest_trade_origin(), (522, 418));
        assert_eq!(trade_cell_pos(0), (10, 39));
        assert_eq!(trade_cell_pos(1), (10, 72));
        assert_eq!(trade_cell_pos(2), (47, 39));
        assert_eq!(trade_cell_pos(9), (158, 72));

        app.game.begin_trade("对手".into());
        app.game.name = "测试侠".into();
        app.game.gold = 5000;
        app.game.inventory = vec![
            UserItemView {
                unique_id: 11, item_index: 221, name: "木剑".into(), count: 1,
                ..Default::default()
            },
        ];
        let (dx, dy) = trade_origin();
        let (gx, gy) = guest_trade_origin();
        assert!(app.mouse_over_ui(dx + 10, dy + 10));
        assert!(app.mouse_over_ui(gx + 10, gy + 10));
        // 金币标签 → 打开交易金币输入框。
        app.game_click_btn((dx + 35 + 5) as f32, (dy + 123 + 5) as f32, 0, false);
        assert!(matches!(app.input_box.as_ref().map(|b| &b.action),
                         Some(InputAction::TradeGold)));
        app.input_box = None;
        app.focus = InputFocus::None;
        // 选中背包物品，再点自己交易栏第 4 格（slot=3）放入；回包后本地移动物品。
        app.game.selected_item = Some(11);
        let (cx, cy) = trade_cell_pos(3);
        app.game_click_btn((dx + cx + 5) as f32, (dy + cy + 5) as f32, 0, false);
        app.handle_event(Ok(ServerMessage::DepositTradeItem { from: 0, to: 3, success: true }));
        assert_eq!(app.game.trade_item(3).map(|i| i.unique_id), Some(11));
        assert_eq!(app.game.inventory[0].unique_id, 0, "移入交易栏后原背包槽保留为空位");
        // 确认按钮切换锁定状态。
        app.game_click_btn((dx + 135 + 5) as f32, (dy + 120 + 5) as f32, 0, false);
        assert!(app.game.trade_locked);
        app.game_click_btn((dx + 135 + 5) as f32, (dy + 120 + 5) as f32, 0, false);
        assert!(!app.game.trade_locked);
        // 右键交易格取回物品（发 RetrieveTradeItem）。
        app.game_click_btn((dx + cx + 5) as f32, (dy + cy + 5) as f32, 2, false);
        // 关闭按钮取消并关闭本地交易窗口。
        app.game_click_btn((dx + TRADE_W - 23 + 5) as f32, (dy + 3 + 5) as f32, 0, false);
        assert!(!app.game.trade_active);
        // 对方窗口仅展示，点击不触发交易变更。
        app.game.begin_trade("对手".into());
        app.game_click_btn((gx + 10 + 5) as f32, (gy + 39 + 5) as f32, 0, false);
        assert!(app.game.trade_active);
        app.game.end_trade();
    }

}
