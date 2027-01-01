//! 社交系统：组队、好友/黑名单、师徒与婚姻入口。
//!
//! 协议沿用 Crystal 包号与字段顺序（见 `rustcrystal_common::protocol`）：
//! - 组队：`SwitchGroup / AddMember / DelMember / GroupInvite` +
//!   `S.SwitchGroup / DeleteGroup / DeleteMember / AddMember / GroupInvite`；
//! - 好友：`AddFriend / RemoveFriend / RefreshFriends / AddMemo` + `S.FriendUpdate`；
//! - 婚姻与师徒：`S.MarriageRequest/DivorceRequest/MentorRequest` 邀请 +
//!   `LoverUpdate/MentorUpdate` 状态持久化（账号库角色扩展列）；
//! - 邮件：`SendMail/ReadMail/CollectParcel/DeleteMail/LockMail/MailCost` +
//!   `S.ReceiveMail/MailSent/ParcelCollected/MailCost`，收件箱保存于账号库第 5 列。

use crate::lock_ext::LockExt;
use crate::net::{push_log, SharedLog, SharedState};
use crate::state::{
    bag_add_item, bag_items, FriendRecord, GUILD_WAR_COST, GuildMemberRecord, GuildRecord,
    MailRecord, RuntimeState, Stage,
};
use rustcrystal_common::protocol::{
    ClientMessage, FriendView, GuildMemberView, GuildRankView, GuildStatusView, MailView,
    ServerMessage,
};
use std::time::{SystemTime, UNIX_EPOCH};

/// 组队人数上限（C# `Globals.MaxGroup`）。
const MAX_GROUP: usize = 15;

fn send_msg(guard: &RuntimeState, session_id: u64, message: ServerMessage) {
    if let Some(session) = guard.sessions.get(&session_id) {
        let _ = session.tx.send(message.encode());
    }
}

fn system(guard: &RuntimeState, session_id: u64, text: impl Into<String>) {
    send_msg(guard, session_id, ServerMessage::Chat {
        message: text.into(),
        chat_type: 1,
    });
}

fn session_name(guard: &RuntimeState, session_id: u64) -> Option<String> {
    let session = guard.sessions.get(&session_id)?;
    let account = session.account.as_ref()?;
    let index = session.char_index?;
    guard.accounts.get(account)?
        .characters.iter()
        .find(|c| c.index == index)
        .map(|c| c.name.clone())
}

fn session_by_name(guard: &RuntimeState, name: &str) -> Option<u64> {
    let target = name.to_lowercase();
    for session in guard.sessions.values() {
        if session.stage != Stage::Game { continue; }
        if let Some(current) = session_name(guard, session.id) {
            if current.to_lowercase() == target {
                return Some(session.id);
            }
        }
    }
    None
}

fn character_by_name(guard: &RuntimeState, name: &str) -> Option<(i32, String)> {
    let target = name.to_lowercase();
    for account in guard.accounts.values() {
        for character in &account.characters {
            if character.name.to_lowercase() == target {
                return Some((character.index, character.name.clone()));
            }
        }
    }
    None
}

fn is_online(guard: &RuntimeState, name: &str) -> bool {
    session_by_name(guard, name).is_some()
}

fn group_index(guard: &RuntimeState, session_id: u64) -> Option<usize> {
    guard.groups.iter().position(|g| g.contains(&session_id))
}

pub fn handle(message: ClientMessage, session_id: u64, state: &SharedState, logs: &SharedLog) {
    let mut guard = state.lock_recover();
    match message {
        ClientMessage::SwitchGroup { allow } => {
            if let Some(session) = guard.sessions.get_mut(&session_id) {
                session.allow_group = allow;
            }
            send_msg(&guard, session_id, ServerMessage::SwitchGroup { allow });
            if !allow && group_index(&guard, session_id).is_some() {
                leave_group(&mut guard, session_id, Some(logs));
            }
        }
        ClientMessage::AddMember { name } => add_member(&mut guard, session_id, name.trim(), logs),
        ClientMessage::DelMember { name } => del_member(&mut guard, session_id, name.trim(), logs),
        ClientMessage::GroupInvite { accept } => group_invite(&mut guard, session_id, accept, logs),
        ClientMessage::AddFriend { name, blocked } => {
            add_friend(&mut guard, session_id, name.trim(), blocked, logs);
        }
        ClientMessage::RemoveFriend { index } => remove_friend(&mut guard, session_id, index, logs),
        ClientMessage::AddMemo { index, memo } => {
            add_memo(&mut guard, session_id, index, memo, logs);
        }
        ClientMessage::RefreshFriends => friends_update(&guard, session_id),
        ClientMessage::RequestGuildInfo { kind } => guild_request(&mut guard, session_id, kind),
        ClientMessage::GuildNameReturn { name } => {
            guild_create(&mut guard, session_id, name.trim(), logs);
        }
        ClientMessage::GuildWarReturn { name } => {
            guild_war_return(&mut guard, session_id, name.trim(), logs);
        }
        ClientMessage::EditGuildNotice { notice } => {
            guild_edit_notice(&mut guard, session_id, notice, logs);
        }
        ClientMessage::MarriageRequest { name } => {
            marriage_request(&mut guard, session_id, name.trim(), logs);
        }
        ClientMessage::MarriageReply { accept } => {
            marriage_reply(&mut guard, session_id, accept, logs);
        }
        ClientMessage::ChangeMarriage => change_marriage(&mut guard, session_id),
        ClientMessage::DivorceRequest => divorce_request(&mut guard, session_id, logs),
        ClientMessage::DivorceReply { accept } => {
            divorce_reply(&mut guard, session_id, accept, logs);
        }
        ClientMessage::AddMentor { name } => add_mentor(&mut guard, session_id, name.trim(), logs),
        ClientMessage::MentorReply { accept } => mentor_reply(&mut guard, session_id, accept, logs),
        ClientMessage::AllowMentor => allow_mentor(&mut guard, session_id),
        ClientMessage::CancelMentor => cancel_mentor(&mut guard, session_id, logs),
        ClientMessage::SendMail { name, message, gold, items_idx, stamped } => {
            send_mail(&mut guard, session_id, &name, &message, gold, &items_idx, stamped, logs);
        }
        ClientMessage::ReadMail { mail_id } => read_mail(&mut guard, session_id, mail_id),
        ClientMessage::CollectParcel { mail_id } => collect_parcel(&mut guard, session_id, mail_id),
        ClientMessage::DeleteMail { mail_id } => delete_mail(&mut guard, session_id, mail_id),
        ClientMessage::LockMail { mail_id, lock } => lock_mail(&mut guard, session_id, mail_id, lock),
        ClientMessage::MailCost { gold, items_idx, stamped } => {
            send_msg(&guard, session_id, ServerMessage::MailCost {
                cost: mail_cost(gold, &items_idx, stamped),
            });
        }
        _ => {}
    }
}

/// 玩家断线时清理组队与待处理邀请（在移除 session 之前调用）。
pub fn on_disconnect(guard: &mut RuntimeState, session_id: u64) {
    if group_index(guard, session_id).is_some() {
        leave_group(guard, session_id, None);
    }
    for session in guard.sessions.values_mut() {
        if session.group_invite == Some(session_id) { session.group_invite = None; }
        if session.marriage_invite == Some(session_id) { session.marriage_invite = None; }
        if session.divorce_invite == Some(session_id) { session.divorce_invite = None; }
        if session.mentor_invite == Some(session_id) { session.mentor_invite = None; }
    }
}

fn log(logs: Option<&SharedLog>, text: impl Into<String>) {
    if let Some(logs) = logs {
        push_log(logs, text);
    }
}

fn leave_group(guard: &mut RuntimeState, session_id: u64, logs: Option<&SharedLog>) {
    let Some(gi) = group_index(guard, session_id) else { return };
    let leaver_name = session_name(guard, session_id).unwrap_or_default();
    guard.groups[gi].retain(|&member| member != session_id);
    let remaining = guard.groups[gi].clone();
    if remaining.is_empty() {
        guard.groups.remove(gi);
        send_msg(guard, session_id, ServerMessage::DeleteGroup);
        return;
    }
    if remaining.len() == 1 {
        guard.groups.remove(gi);
        send_msg(guard, remaining[0], ServerMessage::DeleteGroup);
        send_msg(guard, session_id, ServerMessage::DeleteGroup);
        log(logs, format!("[组队] {leaver_name} 离开组队，队伍解散"));
        return;
    }
    for &member in &remaining {
        send_msg(guard, member, ServerMessage::DeleteMember { name: leaver_name.clone() });
    }
    send_msg(guard, session_id, ServerMessage::DeleteGroup);
    log(logs, format!("[组队] {leaver_name} 离开组队"));
}

fn add_member(guard: &mut RuntimeState, session_id: u64, name: &str, logs: &SharedLog) {
    let sender_name = session_name(guard, session_id).unwrap_or_default();
    if let Some(gi) = group_index(guard, session_id) {
        if guard.groups[gi][0] != session_id {
            system(guard, session_id, "你不是队长");
            return;
        }
        if guard.groups[gi].len() >= MAX_GROUP {
            system(guard, session_id, "组队人数已达上限");
            return;
        }
    }
    let Some(target) = session_by_name(guard, name) else {
        system(guard, session_id, format!("找不到玩家 {name}"));
        return;
    };
    if target == session_id {
        system(guard, session_id, "不能与自己组队");
        return;
    }
    if !guard.sessions.get(&target).map(|s| s.allow_group).unwrap_or(false) {
        system(guard, session_id, format!("{name} 未开启组队"));
        return;
    }
    if group_index(guard, target).is_some() {
        system(guard, session_id, format!("{name} 已在其他队伍中"));
        return;
    }
    if guard.sessions.get(&target).and_then(|s| s.group_invite).is_some() {
        system(guard, session_id, format!("{name} 正在接受其他组队邀请"));
        return;
    }
    if let Some(session) = guard.sessions.get_mut(&session_id) {
        session.allow_group = true;
    }
    send_msg(guard, session_id, ServerMessage::SwitchGroup { allow: true });
    if let Some(session) = guard.sessions.get_mut(&target) {
        session.group_invite = Some(session_id);
    }
    send_msg(guard, target, ServerMessage::GroupInvite { name: sender_name.clone() });
    push_log(logs, format!("[组队] {sender_name} 邀请 {name}"));
}

fn group_invite(guard: &mut RuntimeState, session_id: u64, accept: bool, logs: &SharedLog) {
    let inviter = guard.sessions.get_mut(&session_id).and_then(|s| s.group_invite.take());
    let Some(inviter) = inviter else {
        system(guard, session_id, "你没有收到组队邀请");
        return;
    };
    let sender_name = session_name(guard, session_id).unwrap_or_default();
    if !accept {
        if let Some(inviter_name) = session_name(guard, inviter) {
            system(guard, inviter, format!("{sender_name} 拒绝了组队邀请"));
            push_log(logs, format!("[组队] {sender_name} 拒绝了 {inviter_name} 的邀请"));
        }
        return;
    }
    if group_index(guard, session_id).is_some() {
        system(guard, session_id, "你已经在一个队伍中");
        return;
    }
    let Some(inviter_name) = session_name(guard, inviter) else {
        system(guard, session_id, "邀请你的玩家已离线");
        return;
    };
    let existing: Vec<u64> = if let Some(gi) = group_index(guard, inviter) {
        if guard.groups[gi][0] != inviter {
            system(guard, session_id, format!("{inviter_name} 已不是队长"));
            return;
        }
        if guard.groups[gi].len() >= MAX_GROUP {
            system(guard, inviter, "组队人数已达上限");
            system(guard, session_id, "对方队伍人数已达上限");
            return;
        }
        guard.groups[gi].clone()
    } else {
        guard.groups.push(vec![inviter]);
        send_msg(guard, inviter, ServerMessage::AddMember { name: inviter_name.clone() });
        vec![inviter]
    };
    if let Some(gi) = group_index(guard, inviter) {
        guard.groups[gi].push(session_id);
    }
    for &member in &existing {
        send_msg(guard, member, ServerMessage::AddMember { name: sender_name.clone() });
    }
    for &member in &existing {
        if let Some(name) = session_name(guard, member) {
            send_msg(guard, session_id, ServerMessage::AddMember { name });
        }
    }
    send_msg(guard, session_id, ServerMessage::AddMember { name: sender_name.clone() });
    push_log(logs, format!("[组队] {sender_name} 加入了 {inviter_name} 的队伍"));
}

fn del_member(guard: &mut RuntimeState, session_id: u64, name: &str, logs: &SharedLog) {
    let Some(gi) = group_index(guard, session_id) else {
        system(guard, session_id, "你不在组队中");
        return;
    };
    if guard.groups[gi][0] != session_id {
        system(guard, session_id, "你不是队长");
        return;
    }
    let sender_name = session_name(guard, session_id).unwrap_or_default();
    if name.to_lowercase() == sender_name.to_lowercase() {
        leave_group(guard, session_id, Some(logs));
        return;
    }
    let target = guard.groups[gi].iter().copied()
        .find(|&member| session_name(guard, member)
            .map(|n| n.to_lowercase() == name.to_lowercase())
            .unwrap_or(false));
    let Some(target) = target else {
        system(guard, session_id, format!("{name} 不在你的队伍中"));
        return;
    };
    let target_name = session_name(guard, target).unwrap_or_else(|| name.to_string());
    send_msg(guard, target, ServerMessage::DeleteGroup);
    guard.groups[gi].retain(|&member| member != target);
    let remaining = guard.groups[gi].clone();
    if remaining.len() <= 1 {
        guard.groups.remove(gi);
        if let Some(&last) = remaining.first() {
            send_msg(guard, last, ServerMessage::DeleteGroup);
        }
    } else {
        for &member in &remaining {
            send_msg(guard, member, ServerMessage::DeleteMember { name: target_name.clone() });
        }
    }
    push_log(logs, format!("[组队] {sender_name} 移除了 {target_name}"));
}

// ---------------------------------------------------------------------------
// 好友 / 黑名单
// ---------------------------------------------------------------------------

fn add_friend(guard: &mut RuntimeState, session_id: u64, name: &str, blocked: bool, logs: &SharedLog) {
    let (account_name, self_name) = {
        let Some(session) = guard.sessions.get(&session_id) else { return };
        let Some(account) = session.account.clone() else { return };
        (account, session_name(guard, session_id).unwrap_or_default())
    };
    let Some((index, target_name)) = character_by_name(guard, name) else {
        system(guard, session_id, format!("玩家 {name} 不存在"));
        return;
    };
    if target_name.to_lowercase() == self_name.to_lowercase() {
        system(guard, session_id, "不能添加自己");
        return;
    }
    let Some(account) = guard.accounts.get_mut(&account_name) else { return };
    if account.friends.iter().any(|f| f.index == index) {
        system(guard, session_id, format!("{target_name} 已经在列表中"));
        return;
    }
    account.friends.push(FriendRecord {
        index,
        name: target_name.clone(),
        memo: String::new(),
        blocked,
    });
    guard.save_account(&account_name);
    push_log(logs, format!("[好友] {self_name} 添加 {target_name}（黑名单={blocked}）"));
    friends_update(guard, session_id);
}

fn remove_friend(guard: &mut RuntimeState, session_id: u64, index: i32, logs: &SharedLog) {
    let account_name = guard.sessions.get(&session_id).and_then(|s| s.account.clone());
    let Some(account_name) = account_name else { return };
    let removed = {
        let Some(account) = guard.accounts.get_mut(&account_name) else { return };
        let before = account.friends.len();
        account.friends.retain(|f| f.index != index);
        before != account.friends.len()
    };
    if removed {
        guard.save_account(&account_name);
        push_log(logs, format!("[好友] 会话 #{session_id} 移除好友索引 {index}"));
    }
    friends_update(guard, session_id);
}

fn add_memo(guard: &mut RuntimeState, session_id: u64, index: i32, memo: String, logs: &SharedLog) {
    if memo.trim().is_empty() || memo.chars().count() > 200 {
        return;
    }
    let account_name = guard.sessions.get(&session_id).and_then(|s| s.account.clone());
    let Some(account_name) = account_name else { return };
    let updated = {
        let Some(account) = guard.accounts.get_mut(&account_name) else { return };
        match account.friends.iter_mut().find(|f| f.index == index) {
            Some(friend) => {
                friend.memo = memo;
                true
            }
            None => false,
        }
    };
    if updated {
        guard.save_account(&account_name);
        push_log(logs, format!("[好友] 更新好友索引 {index} 的备注"));
        friends_update(guard, session_id);
    }
}

fn friends_update(guard: &RuntimeState, session_id: u64) {
    let Some(session) = guard.sessions.get(&session_id) else { return };
    let Some(account_name) = session.account.as_ref() else { return };
    let Some(account) = guard.accounts.get(account_name) else { return };
    let friends: Vec<FriendView> = account.friends.iter().map(|f| FriendView {
        index: f.index,
        name: f.name.clone(),
        memo: f.memo.clone(),
        blocked: f.blocked,
        online: is_online(guard, &f.name),
    }).collect();
    send_msg(guard, session_id, ServerMessage::FriendUpdate { friends });
}


// ---------------------------------------------------------------------------
// 行会（简化版：创建 / 状态 / 公告 / 成员列表；数据保存在内存）
// ---------------------------------------------------------------------------

fn guild_index_of(guard: &RuntimeState, name: &str) -> Option<(usize, usize)> {
    let target = name.to_lowercase();
    for (gi, guild) in guard.guilds.iter().enumerate() {
        for (mi, member) in guild.members.iter().enumerate() {
            if member.name.to_lowercase() == target {
                return Some((gi, mi));
            }
        }
    }
    None
}

/// 会话当前所属行会下标（C# `PlayerObject.MyGuild`），供 PK 结算等模块使用。
pub(crate) fn session_guild_index(guard: &RuntimeState, session_id: u64) -> Option<usize> {
    let name = session_name(guard, session_id)?;
    guild_index_of(guard, &name).map(|(gi, _)| gi)
}

fn guild_rank_name(rank: u8) -> &'static str {
    if rank == 0 { "会长" } else { "成员" }
}

fn guild_rank_options(rank: u8) -> u8 {
    if rank == 0 { 0xFF } else { 0 }
}

fn guild_status_view(guild: &GuildRecord, member: &GuildMemberRecord) -> GuildStatusView {
    GuildStatusView {
        guild_name: guild.name.clone(),
        guild_rank_name: guild_rank_name(member.rank).to_string(),
        level: guild.level,
        experience: guild.experience,
        max_experience: guild.max_experience,
        gold: guild.gold,
        spare_points: 0,
        member_count: guild.members.len() as i32,
        max_members: 50,
        voting: false,
        item_count: 0,
        buff_count: 0,
        my_options: guild_rank_options(member.rank),
        my_rank_id: member.rank as i32,
    }
}

fn guild_ranks_view(guard: &RuntimeState, gi: usize) -> Vec<GuildRankView> {
    let guild = &guard.guilds[gi];
    let mut ranks = Vec::new();
    for (rank_id, rank_name) in [(0u8, "会长"), (1u8, "成员")] {
        let members: Vec<GuildMemberView> = guild.members.iter()
            .filter(|m| m.rank == rank_id)
            .map(|m| GuildMemberView {
                name: m.name.clone(),
                id: m.id,
                last_login: m.last_login,
                has_voted: m.has_voted,
                online: is_online(guard, &m.name),
            })
            .collect();
        ranks.push(GuildRankView {
            name: rank_name.to_string(),
            options: guild_rank_options(rank_id),
            index: rank_id as i32,
            members,
        });
    }
    ranks
}

fn send_guild_update(guard: &RuntimeState, session_id: u64) {
    let name = session_name(guard, session_id).unwrap_or_default();
    let Some((gi, mi)) = guild_index_of(guard, &name) else {
        send_msg(guard, session_id, ServerMessage::GuildStatus(GuildStatusView::default()));
        return;
    };
    let status = guild_status_view(&guard.guilds[gi], &guard.guilds[gi].members[mi]);
    let notice = guard.guilds[gi].notice.clone();
    let ranks = guild_ranks_view(guard, gi);
    send_msg(guard, session_id, ServerMessage::GuildStatus(status));
    send_msg(guard, session_id, ServerMessage::GuildNoticeChange { notice });
    send_msg(guard, session_id, ServerMessage::GuildMemberChange {
        name: String::new(),
        rank_index: 0,
        status: 255,
        ranks,
    });
}

fn guild_request(guard: &mut RuntimeState, session_id: u64, _kind: u8) {
    send_guild_update(guard, session_id);
}

fn guild_create(guard: &mut RuntimeState, session_id: u64, name: &str, logs: &SharedLog) {
    let count = name.chars().count();
    if !(3..=20).contains(&count) {
        system(guard, session_id, "行会名称长度必须为 3~20 个字符");
        return;
    }
    if name.contains('\\') {
        system(guard, session_id, "行会名中不能使用 \\ 符号");
        return;
    }
    let Some(self_name) = session_name(guard, session_id) else { return };
    if guild_index_of(guard, &self_name).is_some() {
        system(guard, session_id, "你已经在一个行会中");
        return;
    }
    if guard.guilds.iter().any(|g| g.name.to_lowercase() == name.to_lowercase()) {
        system(guard, session_id, format!("行会 {name} 已存在"));
        return;
    }
    let char_index = guard.sessions.get(&session_id).and_then(|s| s.char_index).unwrap_or(0);
    guard.guilds.push(GuildRecord {
        name: name.to_string(),
        level: 1,
        experience: 0,
        max_experience: 100_000,
        gold: 0,
        notice: vec![format!("欢迎加入「{name}」！")],
        members: vec![GuildMemberRecord {
            name: self_name.clone(),
            id: char_index,
            rank: 0,
            last_login: 0,
            has_voted: false,
        }],
    });
    push_log(logs, format!("[行会] {self_name} 创建行会「{name}」"));
    system(guard, session_id, format!("行会「{name}」创建成功"));
    send_guild_update(guard, session_id);
}

fn guild_edit_notice(
    guard: &mut RuntimeState,
    session_id: u64,
    notice: Vec<String>,
    logs: &SharedLog,
) {
    let Some(self_name) = session_name(guard, session_id) else { return };
    let Some((gi, mi)) = guild_index_of(guard, &self_name) else {
        system(guard, session_id, "你不在任何公会中。");
        return;
    };
    if guard.guilds[gi].members[mi].rank != 0 {
        system(guard, session_id, "你没有修改行会公告的权限");
        return;
    }
    let mut lines: Vec<String> = notice.into_iter()
        .map(|line| line.chars().take(120).collect::<String>())
        .collect();
    while lines.last().map(|l| l.trim().is_empty()).unwrap_or(false) {
        lines.pop();
    }
    if lines.len() > 40 {
        lines.truncate(40);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    guard.guilds[gi].notice = lines.clone();
    let guild_name = guard.guilds[gi].name.clone();
    let members: Vec<String> = guard.guilds[gi].members.iter().map(|m| m.name.clone()).collect();
    for member in members {
        if let Some(target) = session_by_name(guard, &member) {
            send_msg(guard, target, ServerMessage::GuildNoticeChange { notice: lines.clone() });
        }
    }
    push_log(logs, format!("[行会] {self_name} 更新了「{guild_name}」的公告"));
}

// --------------------------------------------------------------------------- 行会战

/// 行会频道广播：向行会全部在线成员发消息（C# `GuildObject.SendMessage(ChatType.Guild)`，
/// `ChatType.Guild = 8`）。
fn guild_broadcast(guard: &RuntimeState, guild_index: usize, message: &str) {
    let members: Vec<String> = guard.guilds.get(guild_index)
        .map(|g| g.members.iter().map(|m| m.name.clone()).collect())
        .unwrap_or_default();
    for member in members {
        if let Some(sid) = session_by_name(guard, &member) {
            send_msg(guard, sid, ServerMessage::Chat {
                message: message.to_string(), chat_type: 8,
            });
        }
    }
}

/// 本地化文案，缺键时退回内置中文（`RuntimeState.text` 缺键原样返回 key）。
fn war_text(guard: &RuntimeState, key: &str, fallback: &str) -> String {
    let raw = guard.text(key);
    if raw == key { fallback.to_string() } else { raw }
}

/// 宣战（C# `PlayerObject.GuildWarReturn`，`PlayerObject.cs:11689`）：
/// 仅会长（`Ranks[0]`）可用且静默校验；目标行会存在、非本会、未在战中，
/// 金库金币 ≥ `Guild_WarCost(3000)`，成功扣款并登记 180 分钟战争。
fn guild_war_return(
    guard: &mut RuntimeState,
    session_id: u64,
    name: &str,
    logs: &SharedLog,
) {
    let self_name = session_name(guard, session_id).unwrap_or_default();
    let Some((my_gi, my_mi)) = guild_index_of(guard, &self_name) else { return };
    // C#：`if (MyGuild == null || MyGuildRank != MyGuild.Ranks[0]) return;`（非会长静默返回）。
    if guard.guilds[my_gi].members[my_mi].rank != 0 { return; }
    if name.is_empty() { return; }
    let Some(enemy_gi) = guard.guilds.iter()
        .position(|g| g.name.eq_ignore_ascii_case(name))
    else {
        let fallback = format!("行会 {name} 不存在。");
        let text = war_text(guard, "GuildNotFound", &fallback);
        system(guard, session_id, text);
        return;
    };
    if enemy_gi == my_gi {
        system(guard, session_id, war_text(guard, "CannotWarOwnGuild", "不能与自己的帮会开战。"));
        return;
    }
    if guard.guild_at_war(my_gi, enemy_gi) {
        system(guard, session_id, war_text(guard, "AlreadyAtWarWithGuild", "已与该帮会处于战争状态。"));
        return;
    }
    if guard.guilds[my_gi].gold < GUILD_WAR_COST {
        system(guard, session_id, war_text(guard, "GuildBankFundsInsufficient", "行会金库资金不足。"));
        return;
    }
    let now = guard.time_ms;
    let (my_guild_name, enemy_name) = (
        guard.guilds[my_gi].name.clone(),
        guard.guilds[enemy_gi].name.clone(),
    );
    if !guard.go_to_war(my_gi, enemy_gi, now) { return; }
    guard.guilds[my_gi].gold -= GUILD_WAR_COST;
    // C# 还下发 `S.GuildStorageGoldChange(Type=2)`；客户端尚未实现该包，跳过。
    let self_text = war_text(guard, "YouStartedWarWith", "你已与 {0} 开战。")
        .replace("{0}", &enemy_name);
    system(guard, session_id, self_text);
    let enemy_text = war_text(guard, "HasStartedWar", "{0} 已发起战争。")
        .replace("{0}", &my_guild_name);
    guild_broadcast(guard, enemy_gi, &enemy_text);
    push_log(logs, format!("[行会战] {my_guild_name} 向 {enemy_name} 宣战（{GUILD_WAR_COST} 金币）"));
}

/// GM 聊天命令 `@STARTWAR <行会名>`（C# `PlayerObject.Chat` case "STARTWAR"，`PlayerObject.cs:4135`）：
/// GM 且会长才能宣战，不扣金库金币（与原版 GM 分支一致）。
fn chat_start_war(
    guard: &mut RuntimeState,
    session_id: u64,
    enemy_name: &str,
    logs: &SharedLog,
) {
    let is_gm = guard.sessions.get(&session_id)
        .map(|s| s.stage == Stage::Game && s.is_gm).unwrap_or(false);
    if !is_gm || enemy_name.is_empty() { return; }
    let self_name = session_name(guard, session_id).unwrap_or_default();
    let Some((my_gi, my_mi)) = guild_index_of(guard, &self_name) else {
        system(guard, session_id, war_text(guard, "NotInGuild", "你必须加入帮会才能发起战争"));
        return;
    };
    // C#：`if (MyGuild.Ranks[0] != MyGuildRank)` → 仅会长（rank == 0）。
    if guard.guilds[my_gi].members[my_mi].rank != 0 {
        system(guard, session_id, war_text(guard, "YouMustBeLeaderToStartWar", "你必须是会长才能发动战争。"));
        return;
    }
    let Some(enemy_gi) = guard.guilds.iter()
        .position(|g| g.name.eq_ignore_ascii_case(enemy_name))
    else {
        let fallback = format!("行会 {enemy_name} 不存在。");
        let text = war_text(guard, "GuildNotFound", &fallback);
        system(guard, session_id, text);
        return;
    };
    if enemy_gi == my_gi {
        system(guard, session_id, war_text(guard, "CannotWarOwnGuild", "不能与自己的帮会开战。"));
        return;
    }
    if guard.guild_at_war(my_gi, enemy_gi) {
        system(guard, session_id, war_text(guard, "AlreadyAtWarWithGuild", "已与该帮会处于战争状态。"));
        return;
    }
    let now = guard.time_ms;
    let (my_guild_name, enemy) = (
        guard.guilds[my_gi].name.clone(),
        guard.guilds[enemy_gi].name.clone(),
    );
    if !guard.go_to_war(my_gi, enemy_gi, now) { return; }
    let self_text = war_text(guard, "YouStartedWarWith", "你已与 {0} 开战。")
        .replace("{0}", &enemy);
    system(guard, session_id, self_text);
    let enemy_text = war_text(guard, "HasStartedWar", "{0} 已发起战争。")
        .replace("{0}", &my_guild_name);
    guild_broadcast(guard, enemy_gi, &enemy_text);
    push_log(logs, format!("[行会战] GM {self_name} 使 {my_guild_name} 向 {enemy} 宣战"));
}

/// world tick 周期调用：行会战到期结算（C# `GuildAtWar.Process → EndWar`，
/// 双方行会频道广播 `WarEndedWithGuild`）。
pub fn process_guild_wars(guard: &mut RuntimeState) {
    let now = guard.time_ms;
    let ended = guard.expire_guild_wars(now);
    for (a, b) in ended {
        let name_a = guard.guilds.get(a).map(|g| g.name.clone()).unwrap_or_default();
        let name_b = guard.guilds.get(b).map(|g| g.name.clone()).unwrap_or_default();
        let text_a = war_text(guard, "WarEndedWithGuild", "与 {0} 的战争已结束。")
            .replace("{0}", &name_b);
        let text_b = war_text(guard, "WarEndedWithGuild", "与 {0} 的战争已结束。")
            .replace("{0}", &name_a);
        guild_broadcast(guard, a, &text_a);
        guild_broadcast(guard, b, &text_b);
    }
}

/// 聊天命令：目前只支持 `@createguild` 触发原版行会名称输入流程。
pub fn chat_command(
    state: &SharedState,
    logs: &SharedLog,
    session_id: u64,
    message: &str,
) -> bool {
    let command = message.trim();
    // C# `PlayerObject.Chat` 的 `@LOGIN` + GMPassword 聊天认证（密码留空时禁用）。
    if command.eq_ignore_ascii_case("@login") {
        let mut guard = state.lock_recover();
        let Some(session) = guard.sessions.get_mut(&session_id) else { return true };
        if session.stage != Stage::Game { return true; }
        session.gm_login = true;
        let text = guard.text("EnterGmPassword");
        system(&guard, session_id, &text);
        return true;
    }
    {
        let mut guard = state.lock_recover();
        let waiting = guard.sessions.get(&session_id)
            .map(|s| s.gm_login).unwrap_or(false);
        if waiting {
            let auth_key = format!("gm:{session_id}");
            if guard.auth_throttled(&auth_key) {
                if let Some(session) = guard.sessions.get_mut(&session_id) {
                    session.gm_login = false;
                }
                system(&guard, session_id, "登录尝试过于频繁，请稍后再试");
                return true;
            }
            let password = guard.gm_password.clone();
            let ok = !password.is_empty() && command == password;
            if ok {
                guard.clear_auth_failure(&auth_key);
            } else {
                guard.record_auth_failure(&auth_key);
            }
            if let Some(session) = guard.sessions.get_mut(&session_id) {
                session.gm_login = false;
                if ok { session.is_gm = true; }
            }
            let text = if ok {
                guard.text("YouHaveBeenMadeGM")
            } else {
                guard.text("LoginPasswordInvalid")
            };
            system(&guard, session_id, &text);
            let name = session_name(&guard, session_id).unwrap_or_default();
            if ok {
                push_log(logs, format!("[GM] {name} 通过 GM 密码认证"));
            } else {
                push_log(logs, guard.text("AttemptedGmLogin").replace("{0}", &name));
            }
            return true;
        }
    }
    // C# `PlayerObject.Chat` 的 GM 命令 `@SETQUEST <questID> <questState> [playerName]`。
    // questState 0=取消完成 / 1=标记完成；原版仅 GM（或 TestServer）可用。
    if command.split_whitespace().next()
        .map(|w| w.eq_ignore_ascii_case("@setquest")).unwrap_or(false)
    {
        let parts: Vec<&str> = command.split_whitespace().collect();
        if parts.len() < 3 { return true; }
        let Ok(quest_id) = parts[1].parse::<i32>() else { return true };
        let Ok(quest_state) = parts[2].parse::<i32>() else { return true };
        let mut guard = state.lock_recover();
        let is_gm = guard.sessions.get(&session_id)
            .map(|s| s.stage == Stage::Game && s.is_gm).unwrap_or(false);
        if !is_gm || quest_id < 1 { return true; }
        let target = if parts.len() > 3 {
            session_by_name(&guard, parts[3])
        } else {
            Some(session_id)
        };
        let Some(target) = target else {
            let name = parts[3];
            let raw = guard.text("PlayerIsNotOnline");
            let text = if raw == "PlayerIsNotOnline" {
                format!("玩家 {name} 不在线。")
            } else {
                raw.replace("{0}", name)
            };
            system(&guard, session_id, text);
            return true;
        };
        let updated = {
            let (account, index) = guard.sessions.get(&target)
                .map(|s| (s.account.clone(), s.char_index))
                .unwrap_or((None, None));
            let target_name = account.as_ref().and_then(|a| guard.accounts.get(a))
                .and_then(|a| a.characters.iter().find(|c| Some(c.index) == index))
                .map(|c| c.name.clone());
            let ok = account.as_ref().and_then(|a| guard.accounts.get_mut(a))
                .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
                .map(|c| c.set_quest_state(quest_id, quest_state))
                .unwrap_or(false);
            target_name.map(|name| (name, ok))
        };
        if let Some((target_name, true)) = updated {
            guard.save_session(target);
            push_log(logs, format!("[GM] {} 设置 {} 的任务 {quest_id} 状态为 {quest_state}",
                session_name(&guard, session_id).unwrap_or_default(), target_name));
        }
        return true;
    }
    if command.eq_ignore_ascii_case("@allowtrade") {
        let mut guard = state.lock_recover();
        let Some(allow) = guard.sessions.get(&session_id).map(|s| !s.allow_trade) else {
            return true;
        };
        if let Some(session) = guard.sessions.get_mut(&session_id) {
            session.allow_trade = allow;
        }
        let text = if allow { "你现在允许他人向你发起交易" } else { "你现在不再允许交易" };
        system(&guard, session_id, text);
        let name = session_name(&guard, session_id).unwrap_or_default();
        push_log(logs, format!("[交易] {name} 切换允许交易：{allow}"));
        return true;
    }
    // C# `PlayerObject.Chat` 的 GM 命令 `@STARTWAR <行会名>`（`PlayerObject.cs:4135`）。
    if command.split_whitespace().next()
        .map(|w| w.eq_ignore_ascii_case("@startwar")).unwrap_or(false)
    {
        let parts: Vec<&str> = command.split_whitespace().collect();
        if parts.len() < 2 { return true; }
        let mut guard = state.lock_recover();
        chat_start_war(&mut guard, session_id, parts[1], logs);
        return true;
    }
    if !command.eq_ignore_ascii_case("@createguild") {
        return false;
    }
    let guard = state.lock_recover();
    let self_name = session_name(&guard, session_id).unwrap_or_default();
    if guild_index_of(&guard, &self_name).is_some() {
        system(&guard, session_id, "你已经在一个行会中");
    } else {
        send_msg(&guard, session_id, ServerMessage::GuildNameRequest);
        push_log(logs, format!("[行会] {self_name} 请求创建行会"));
    }
    true
}

/// 进入游戏时同步社交状态（行会、婚姻、师徒与邮件收件箱）。
pub fn send_initial(guard: &mut RuntimeState, session_id: u64) {
    send_guild_update_if_any(guard, session_id);
    lover_update(guard, session_id);
    mentor_update(guard, session_id);
    send_msg(guard, session_id, ServerMessage::MailCost {
        cost: mail_cost(0, &[], false),
    });
    send_mails(guard, session_id);
}

fn send_guild_update_if_any(guard: &RuntimeState, session_id: u64) {
    let name = session_name(guard, session_id).unwrap_or_default();
    if let Some((gi, mi)) = guild_index_of(guard, &name) {
        let status = guild_status_view(&guard.guilds[gi], &guard.guilds[gi].members[mi]);
        let notice = guard.guilds[gi].notice.clone();
        let ranks = guild_ranks_view(guard, gi);
        send_msg(guard, session_id, ServerMessage::GuildStatus(status));
        send_msg(guard, session_id, ServerMessage::GuildNoticeChange { notice });
        send_msg(guard, session_id, ServerMessage::GuildMemberChange {
            name: String::new(), rank_index: 0, status: 255, ranks,
        });
    } else {
        send_msg(guard, session_id, ServerMessage::GuildStatus(GuildStatusView::default()));
    }
}

// ---------------------------------------------------------------------------
// 婚姻 / 师徒
// ---------------------------------------------------------------------------

const MIN_MARRIAGE_LEVEL: u16 = 10;
const MIN_MENTOR_GAP: u16 = 10;

fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// 会话当前角色的账号名与角色快照。
fn session_character(guard: &RuntimeState, session_id: u64)
    -> Option<(String, crate::state::Character)>
{
    let session = guard.sessions.get(&session_id)?;
    let account = session.account.clone()?;
    let index = session.char_index?;
    let character = guard.accounts.get(&account)?
        .characters.iter().find(|c| c.index == index)?.clone();
    Some((account, character))
}

/// 按角色索引找账号名与角色快照。
fn character_by_index(guard: &RuntimeState, index: i32)
    -> Option<(String, crate::state::Character)>
{
    for (name, account) in &guard.accounts {
        if let Some(c) = account.characters.iter().find(|c| c.index == index) {
            return Some((name.clone(), c.clone()));
        }
    }
    None
}

fn account_of_character(guard: &RuntimeState, index: i32) -> Option<String> {
    guard.accounts.iter()
        .find(|(_, a)| a.characters.iter().any(|c| c.index == index))
        .map(|(name, _)| name.clone())
}

fn update_character(
    guard: &mut RuntimeState,
    account: &str,
    index: i32,
    edit: impl FnOnce(&mut crate::state::Character),
) -> bool {
    let Some(character) = guard.accounts.get_mut(account)
        .and_then(|a| a.characters.iter_mut().find(|c| c.index == index)) else { return false };
    edit(character);
    guard.save_account(account);
    true
}

/// 同步婚姻状态（配偶名、结婚日期、所在地图、结婚天数）。
fn lover_update(guard: &RuntimeState, session_id: u64) {
    let Some((_, character)) = session_character(guard, session_id) else { return };
    let (name, map_name) = if character.lover_index != 0 {
        character_by_index(guard, character.lover_index)
            .map(|(_, c)| (c.name, c.map)).unwrap_or_default()
    } else {
        (String::new(), String::new())
    };
    let married_days = if character.lover_date > 0 {
        ((now_secs() - character.lover_date) / 86_400).max(0).min(i16::MAX as i64) as i16
    } else { 0 };
    send_msg(guard, session_id, ServerMessage::LoverUpdate {
        name, date: character.lover_date, map_name, married_days,
    });
}

/// 同步师徒状态：有师父显示师父，否则显示第一个徒弟。
fn mentor_update(guard: &RuntimeState, session_id: u64) {
    let Some((_, character)) = session_character(guard, session_id) else { return };
    let partner = if character.mentor_index != 0 {
        character_by_index(guard, character.mentor_index).map(|(_, c)| c)
    } else {
        guard.accounts.values().flat_map(|a| a.characters.iter())
            .find(|c| c.mentor_index == character.index).cloned()
    };
    let Some(partner) = partner else {
        send_msg(guard, session_id, ServerMessage::MentorUpdate {
            name: String::new(), level: 0, online: false, mentee_exp: 0,
        });
        return;
    };
    send_msg(guard, session_id, ServerMessage::MentorUpdate {
        name: partner.name.clone(),
        level: partner.level,
        online: is_online(guard, &partner.name),
        mentee_exp: character.mentee_exp,
    });
}

fn marriage_request(guard: &mut RuntimeState, session_id: u64, name: &str, logs: &SharedLog) {
    let Some((_, character)) = session_character(guard, session_id) else { return };
    if character.level < MIN_MARRIAGE_LEVEL {
        system(guard, session_id, format!("结婚需要达到 {MIN_MARRIAGE_LEVEL} 级"));
        return;
    }
    if character.lover_index != 0 {
        system(guard, session_id, "你已经结婚了");
        return;
    }
    let Some((index, target_name)) = character_by_name(guard, name) else {
        system(guard, session_id, format!("找不到玩家 {name}"));
        return;
    };
    if index == character.index {
        system(guard, session_id, "不能向自己求婚");
        return;
    }
    let Some((_, target)) = character_by_index(guard, index) else { return };
    if target.lover_index != 0 || !target.allow_marriage || target.level < MIN_MARRIAGE_LEVEL {
        system(guard, session_id, "对方目前不能接受求婚");
        return;
    }
    let Some(target_session) = session_by_name(guard, &target_name) else {
        system(guard, session_id, format!("{target_name} 当前不在线"));
        return;
    };
    push_log(logs, format!("[婚姻] {} 向 {target_name} 求婚", character.name));
    if let Some(session) = guard.sessions.get_mut(&target_session) {
        session.marriage_invite = Some(session_id);
    }
    send_msg(guard, target_session, ServerMessage::MarriageRequest { name: character.name });
    system(guard, session_id, format!("已向 {target_name} 发送求婚请求"));
}

fn marriage_reply(guard: &mut RuntimeState, session_id: u64, accept: bool, logs: &SharedLog) {
    let inviter = guard.sessions.get_mut(&session_id).and_then(|s| s.marriage_invite.take());
    let Some(inviter) = inviter else {
        system(guard, session_id, "你没有收到求婚请求");
        return;
    };
    let Some((acc_a, a)) = session_character(guard, session_id) else { return };
    let Some((acc_b, b)) = session_character(guard, inviter) else {
        system(guard, session_id, "求婚者已离线");
        return;
    };
    if !accept {
        system(guard, inviter, format!("{} 拒绝了你的求婚", a.name));
        return;
    }
    if a.lover_index != 0 || b.lover_index != 0 {
        system(guard, session_id, "双方必须都未婚");
        return;
    }
    let date = now_secs();
    update_character(guard, &acc_a, a.index, |c| { c.lover_index = b.index; c.lover_date = date; });
    update_character(guard, &acc_b, b.index, |c| { c.lover_index = a.index; c.lover_date = date; });
    push_log(logs, format!("[婚姻] {} 与 {} 结婚", a.name, b.name));
    system(guard, session_id, format!("你与 {} 结婚了", b.name));
    system(guard, inviter, format!("你与 {} 结婚了", a.name));
    lover_update(guard, session_id);
    lover_update(guard, inviter);
}

fn change_marriage(guard: &mut RuntimeState, session_id: u64) {
    let Some((account, character)) = session_character(guard, session_id) else { return };
    let allow = !character.allow_marriage;
    update_character(guard, &account, character.index, |c| c.allow_marriage = allow);
    system(guard, session_id, if allow { "已允许接收求婚" } else { "已关闭接收求婚" });
}

fn divorce_request(guard: &mut RuntimeState, session_id: u64, logs: &SharedLog) {
    let Some((_, character)) = session_character(guard, session_id) else { return };
    if character.lover_index == 0 {
        system(guard, session_id, "你还没有结婚");
        return;
    }
    let Some((_, lover)) = character_by_index(guard, character.lover_index) else {
        system(guard, session_id, "找不到配偶信息");
        return;
    };
    let Some(to) = session_by_name(guard, &lover.name) else {
        system(guard, session_id, "配偶当前不在线");
        return;
    };
    if let Some(session) = guard.sessions.get_mut(&to) {
        session.divorce_invite = Some(session_id);
    }
    send_msg(guard, to, ServerMessage::DivorceRequest { name: character.name.clone() });
    system(guard, session_id, "已发送离婚申请");
    push_log(logs, format!("[婚姻] {} 向 {} 申请离婚", character.name, lover.name));
}

fn divorce_reply(guard: &mut RuntimeState, session_id: u64, accept: bool, logs: &SharedLog) {
    let inviter = guard.sessions.get_mut(&session_id).and_then(|s| s.divorce_invite.take());
    let Some(inviter) = inviter else {
        system(guard, session_id, "你没有收到离婚申请");
        return;
    };
    let Some((acc_a, a)) = session_character(guard, session_id) else { return };
    let Some((acc_b, b)) = session_character(guard, inviter) else { return };
    if !accept {
        system(guard, inviter, format!("{} 拒绝了离婚申请", a.name));
        return;
    }
    update_character(guard, &acc_a, a.index, |c| { c.lover_index = 0; c.lover_date = 0; });
    update_character(guard, &acc_b, b.index, |c| { c.lover_index = 0; c.lover_date = 0; });
    push_log(logs, format!("[婚姻] {} 与 {} 离婚", a.name, b.name));
    system(guard, session_id, "已解除婚姻关系");
    system(guard, inviter, "已解除婚姻关系");
    lover_update(guard, session_id);
    lover_update(guard, inviter);
}

fn add_mentor(guard: &mut RuntimeState, session_id: u64, name: &str, logs: &SharedLog) {
    let Some((_, character)) = session_character(guard, session_id) else { return };
    if character.mentor_index != 0 {
        system(guard, session_id, "你已经有师父了");
        return;
    }
    let Some((index, target_name)) = character_by_name(guard, name) else {
        system(guard, session_id, format!("找不到玩家 {name}"));
        return;
    };
    if index == character.index {
        system(guard, session_id, "不能拜自己为师");
        return;
    }
    let Some((_, target)) = character_by_index(guard, index) else { return };
    if !target.allow_mentor {
        system(guard, session_id, format!("{target_name} 未开启收徒"));
        return;
    }
    if target.level < character.level.saturating_add(MIN_MENTOR_GAP) {
        system(guard, session_id, format!("师父等级需至少高出 {MIN_MENTOR_GAP} 级"));
        return;
    }
    let Some(to) = session_by_name(guard, &target_name) else {
        system(guard, session_id, format!("{target_name} 当前不在线"));
        return;
    };
    if let Some(session) = guard.sessions.get_mut(&to) {
        session.mentor_invite = Some(session_id);
    }
    send_msg(guard, to, ServerMessage::MentorRequest {
        name: character.name.clone(), level: character.level,
    });
    system(guard, session_id, format!("已向 {target_name} 发送拜师请求"));
    push_log(logs, format!("[师徒] {} 向 {target_name} 拜师", character.name));
}

fn mentor_reply(guard: &mut RuntimeState, session_id: u64, accept: bool, logs: &SharedLog) {
    let inviter = guard.sessions.get_mut(&session_id).and_then(|s| s.mentor_invite.take());
    let Some(inviter) = inviter else {
        system(guard, session_id, "你没有收到拜师请求");
        return;
    };
    let Some((acc_mentor, mentor)) = session_character(guard, session_id) else { return };
    let Some((acc_student, student)) = session_character(guard, inviter) else { return };
    if !accept {
        system(guard, inviter, format!("{} 拒绝了你的拜师请求", mentor.name));
        return;
    }
    if student.mentor_index != 0 {
        system(guard, inviter, "对方已经有师父了");
        return;
    }
    update_character(guard, &acc_student, student.index, |c| c.mentor_index = mentor.index);
    push_log(logs, format!("[师徒] {} 收 {} 为徒", mentor.name, student.name));
    system(guard, session_id, format!("{} 已成为你的徒弟", student.name));
    system(guard, inviter, format!("{} 已成为你的师父", mentor.name));
    let _ = acc_mentor;
    mentor_update(guard, session_id);
    mentor_update(guard, inviter);
}

fn allow_mentor(guard: &mut RuntimeState, session_id: u64) {
    let Some((account, character)) = session_character(guard, session_id) else { return };
    let allow = !character.allow_mentor;
    update_character(guard, &account, character.index, |c| c.allow_mentor = allow);
    system(guard, session_id, if allow { "已允许收徒" } else { "已关闭收徒" });
}

fn cancel_mentor(guard: &mut RuntimeState, session_id: u64, logs: &SharedLog) {
    let Some((_, character)) = session_character(guard, session_id) else { return };
    let mut targets: Vec<(String, i32)> = Vec::new();
    if character.mentor_index != 0 {
        if let Some((account, _)) = character_by_index(guard, character.mentor_index) {
            targets.push((account, character.index));
        }
    } else {
        for (account, acc) in &guard.accounts {
            for c in &acc.characters {
                if c.mentor_index == character.index {
                    targets.push((account.clone(), c.index));
                }
            }
        }
    }
    if targets.is_empty() {
        system(guard, session_id, "当前没有师徒关系");
        return;
    }
    for (account, index) in targets {
        update_character(guard, &account, index, |c| c.mentor_index = 0);
    }
    push_log(logs, format!("[师徒] {} 解除师徒关系", character.name));
    system(guard, session_id, "已解除师徒关系");
    mentor_update(guard, session_id);
    for (name, _) in guard.accounts.values()
        .flat_map(|a| a.characters.iter())
        .filter(|c| c.mentor_index == character.index)
        .map(|c| (c.name.clone(), ())).collect::<Vec<_>>()
    {
        if let Some(to) = session_by_name(guard, &name) { mentor_update(guard, to); }
    }
}

// ---------------------------------------------------------------------------
// 邮件系统（收件箱持久化在账号库第 5 列）
// ---------------------------------------------------------------------------

/// 邮费：原版 `MailSystem.ini` 的 CostPer1k=100 / InsurancePerItem=5，带邮票免费。
fn mail_cost(gold: u32, items_idx: &[u64], stamped: bool) -> u32 {
    if stamped { return 0; }
    let items = items_idx.iter().filter(|&&id| id != 0).count() as u32;
    100 + (gold / 1000) * 100 + items * 5
}

fn account_of(guard: &RuntimeState, session_id: u64) -> Option<String> {
    guard.sessions.get(&session_id)?.account.clone()
}

fn mails_view(guard: &RuntimeState, session_id: u64) -> Vec<MailView> {
    let Some(account_name) = account_of(guard, session_id) else { return Vec::new() };
    let Some(account) = guard.accounts.get(&account_name) else { return Vec::new() };
    account.mails.iter().map(|m| MailView {
        mail_id: m.mail_id,
        sender_name: m.sender_name.clone(),
        message: m.message.clone(),
        opened: m.opened,
        locked: m.locked,
        can_reply: m.can_reply,
        collected: m.collected,
        date_sent: m.date_sent,
        gold: m.gold,
        items: m.items.iter().map(|i| crate::items::item_view(guard, i)).collect(),
    }).collect()
}

fn send_mails(guard: &RuntimeState, session_id: u64) {
    send_msg(guard, session_id, ServerMessage::ReceiveMail { mails: mails_view(guard, session_id) });
}

/// 金币/背包变化后同步客户端状态。
fn sync_character(guard: &RuntimeState, session_id: u64) {
    if let Some((_, character)) = session_character(guard, session_id) {
        send_msg(guard, session_id,
            ServerMessage::CharacterStats(crate::items::stats_message(guard, &character)));
    }
}

fn send_mail(
    guard: &mut RuntimeState,
    session_id: u64,
    name: &str,
    message: &str,
    gold: u32,
    items_idx: &[u64],
    stamped: bool,
    logs: &SharedLog,
) {
    let fail = |guard: &RuntimeState, text: &str| {
        system(guard, session_id, text);
        send_msg(guard, session_id, ServerMessage::MailSent { result: 1 });
    };
    let Some((sender_account, sender)) = session_character(guard, session_id) else { return };
    let Some((target_index, target_name)) = character_by_name(guard, name) else {
        fail(guard, &format!("找不到玩家 {name}"));
        return;
    };
    if target_index == sender.index {
        fail(guard, "不能给自己发邮件");
        return;
    }
    let Some(target_account) = account_of_character(guard, target_index) else { return };
    let cost = mail_cost(gold, items_idx, stamped);
    let total = (gold as u64) + cost as u64;
    if (sender.gold as u64) < total {
        fail(guard, "金币不足，无法支付邮费");
        return;
    }
    let ids: Vec<u64> = items_idx.iter().copied().filter(|&id| id != 0).collect();
    let taken: Vec<crate::state::CharacterItem> = ids.iter()
        .filter_map(|id| bag_items(&sender.inventory).find(|i| i.unique_id == *id).cloned())
        .collect();
    if taken.len() != ids.len() {
        fail(guard, "附件物品无效");
        return;
    }
    let mailbox_full = guard.accounts.get(&target_account)
        .map(|a| a.mails.len() >= 100).unwrap_or(false);
    if mailbox_full {
        fail(guard, "对方邮箱已满");
        return;
    }
    let mail_id = guard.next_mail_id;
    guard.next_mail_id = guard.next_mail_id.saturating_add(1);
    let record = MailRecord {
        mail_id,
        sender_name: sender.name.clone(),
        message: message.chars().take(500).collect(),
        opened: false,
        locked: false,
        can_reply: true,
        collected: false,
        date_sent: now_secs(),
        gold,
        items: taken.clone(),
    };
    {
        let character = guard.accounts.get_mut(&sender_account)
            .and_then(|a| a.characters.iter_mut().find(|c| c.index == sender.index));
        if let Some(character) = character {
            character.gold = (character.gold as u64 - total) as u32;
            for slot in &mut character.inventory {
                if let Some(item) = slot {
                    if ids.contains(&item.unique_id) {
                        *slot = None;
                    }
                }
            }
        }
        if let Some(account) = guard.accounts.get_mut(&target_account) {
            account.mails.push(record);
        }
    }
    guard.save_accounts(&[sender_account.as_str(), target_account.as_str()]);
    push_log(logs, format!("[邮件] {} 向 {} 发送邮件 #{mail_id}", sender.name, target_name));
    send_msg(guard, session_id, ServerMessage::MailSent { result: 0 });
    system(guard, session_id, format!("邮件已发送给 {target_name}（邮费 {cost}）"));
    for item in &taken {
        send_msg(guard, session_id, ServerMessage::DeleteItem {
            unique_id: item.unique_id, count: item.count,
        });
    }
    sync_character(guard, session_id);
    if let Some(to) = session_by_name(guard, &target_name) {
        send_mails(guard, to);
        system(guard, to, format!("收到来自 {} 的邮件", sender.name));
    }
}

fn mail_mut(
    guard: &mut RuntimeState,
    session_id: u64,
    mail_id: u64,
) -> Option<&mut MailRecord> {
    let account_name = account_of(guard, session_id)?;
    guard.accounts.get_mut(&account_name)?
        .mails.iter_mut().find(|m| m.mail_id == mail_id)
}

fn read_mail(guard: &mut RuntimeState, session_id: u64, mail_id: u64) {
    if let Some(mail) = mail_mut(guard, session_id, mail_id) {
        mail.opened = true;
    }
    guard.save_session(session_id);
    send_mails(guard, session_id);
}

fn delete_mail(guard: &mut RuntimeState, session_id: u64, mail_id: u64) {
    let locked = mail_mut(guard, session_id, mail_id).map(|m| m.locked).unwrap_or(false);
    if locked {
        system(guard, session_id, "请先解除邮件的锁定");
        return;
    }
    if let Some(account_name) = account_of(guard, session_id) {
        if let Some(account) = guard.accounts.get_mut(&account_name) {
            account.mails.retain(|m| m.mail_id != mail_id);
        }
    }
    guard.save_session(session_id);
    send_mails(guard, session_id);
}

fn lock_mail(guard: &mut RuntimeState, session_id: u64, mail_id: u64, lock: bool) {
    if let Some(mail) = mail_mut(guard, session_id, mail_id) {
        mail.locked = lock;
    }
    guard.save_session(session_id);
    send_mails(guard, session_id);
}

fn collect_parcel(guard: &mut RuntimeState, session_id: u64, mail_id: u64) {
    let Some((_, character)) = session_character(guard, session_id) else { return };
    let Some(account_name) = account_of(guard, session_id) else { return };
    let Some(mail) = guard.accounts.get(&account_name)
        .and_then(|a| a.mails.iter().find(|m| m.mail_id == mail_id)).cloned() else {
        send_msg(guard, session_id, ServerMessage::ParcelCollected { result: 1 });
        return;
    };
    if mail.collected || (mail.gold == 0 && mail.items.is_empty()) {
        send_msg(guard, session_id, ServerMessage::ParcelCollected { result: 1 });
        return;
    }
    let mut test_bag = character.inventory.clone();
    let all_fit = mail.items.iter().all(|it| {
        let (kind, effect, stack_size) = guard.entities.items.get(&it.item_index)
            .map(|i| (i.kind, i.effect, i.stack_size.max(1)))
            .unwrap_or((0, 0, 1));
        bag_add_item(&mut test_bag, it.clone(), kind, effect, stack_size)
    });
    if (character.gold as u64) + mail.gold as u64 > u32::MAX as u64 || !all_fit {
        send_msg(guard, session_id, ServerMessage::ParcelCollected { result: 1 });
        system(guard, session_id, "背包或金币不足，无法领取附件");
        return;
    }
    let gold = mail.gold;
    let items = mail.items.clone();
    {
        let account = guard.accounts.get_mut(&account_name);
        if let Some(account) = account {
            if let Some(c) = account.characters.iter_mut().find(|c| c.index == character.index) {
                c.gold += gold;
                c.inventory = test_bag;
            }
            if let Some(m) = account.mails.iter_mut().find(|m| m.mail_id == mail_id) {
                m.collected = true;
                m.gold = 0;
                m.items.clear();
            }
        }
    }
    guard.save_account(&account_name);
    send_msg(guard, session_id, ServerMessage::ParcelCollected { result: 0 });
    for item in &items {
        send_msg(guard, session_id,
            ServerMessage::GainedItem(crate::items::item_view(guard, item)));
    }
    sync_character(guard, session_id);
    send_mails(guard, session_id);
    system(guard, session_id, if gold > 0 {
        format!("领取附件成功，获得 {gold} 金币")
    } else {
        "领取附件成功".to_string()
    });
}
