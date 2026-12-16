//! 社交系统：组队、好友/黑名单、师徒与婚姻入口。
//!
//! 协议沿用 Crystal 包号与字段顺序（见 `rustcrystal_common::protocol`）：
//! - 组队：`SwitchGroup / AddMember / DelMember / GroupInvite` +
//!   `S.SwitchGroup / DeleteGroup / DeleteMember / AddMember / GroupInvite`；
//! - 好友：`AddFriend / RemoveFriend / RefreshFriends / AddMemo` + `S.FriendUpdate`；
//! - 婚姻与师徒：保留完整收发入口，当前作为纵切占位由系统频道提示暂未开放。

use crate::net::{push_log, SharedLog, SharedState};
use crate::state::{FriendRecord, GuildMemberRecord, GuildRecord, RuntimeState, Stage};
use rustcrystal_common::protocol::{
    ClientMessage, FriendView, GuildMemberView, GuildRankView, GuildStatusView, ServerMessage,
};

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
    let mut guard = state.lock().unwrap();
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
        ClientMessage::EditGuildNotice { notice } => {
            guild_edit_notice(&mut guard, session_id, notice, logs);
        }
        ClientMessage::AddMentor { .. } | ClientMessage::AllowMentor | ClientMessage::CancelMentor => {
            system(&guard, session_id, "师徒系统暂未开放");
        }
        ClientMessage::MarriageRequest
        | ClientMessage::MarriageReply { .. }
        | ClientMessage::ChangeMarriage
        | ClientMessage::DivorceRequest => {
            system(&guard, session_id, "婚姻系统暂未开放");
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
        if session.group_invite == Some(session_id) {
            session.group_invite = None;
        }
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
    guard.save();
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
        guard.save();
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
        guard.save();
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

/// 聊天命令：目前只支持 `@createguild` 触发原版行会名称输入流程。
pub fn chat_command(
    state: &SharedState,
    logs: &SharedLog,
    session_id: u64,
    message: &str,
) -> bool {
    let command = message.trim();
    if !command.eq_ignore_ascii_case("@createguild") {
        return false;
    }
    let guard = state.lock().unwrap();
    let self_name = session_name(&guard, session_id).unwrap_or_default();
    if guild_index_of(&guard, &self_name).is_some() {
        system(&guard, session_id, "你已经在一个行会中");
    } else {
        send_msg(&guard, session_id, ServerMessage::GuildNameRequest);
        push_log(logs, format!("[行会] {self_name} 请求创建行会"));
    }
    true
}

/// 进入游戏时同步初始社交状态（行会为空、婚姻/师徒为空）。
pub fn send_initial(guard: &mut RuntimeState, session_id: u64) {
    send_guild_update_if_any(guard, session_id);
    send_msg(guard, session_id, ServerMessage::LoverUpdate {
        name: String::new(),
        date: 0,
        map_name: String::new(),
        married_days: 0,
    });
    send_msg(guard, session_id, ServerMessage::MentorUpdate {
        name: String::new(),
        level: 0,
        online: false,
        mentee_exp: 0,
    });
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
