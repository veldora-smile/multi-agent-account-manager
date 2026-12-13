//! Group-turn prompt templates, following the active app language.
//!
//! The frontend locale files (`src/locales/id.ts`, `src/locales/en.ts`) hold
//! the same strings under their Chinese source keys — keep both in sync. The
//! `zh` variant reproduces the pre-v0.5.5 hardcoded Mandarin templates
//! exactly, so Chinese-language users see zero behaviour change.
//!
//! Templates are phrased as instructions that shape the reply (concise,
//! to-the-point, aware of the group context / stage / role), not as inert
//! info. The user's own message text is never altered — only the wrapper
//! around it is translated.
//!
//! Placeholders: `{0}` / `{1}` are filled with `.replace()` at the call
//! site (the strings are not `format!` literals, so `format!` cannot take
//! them).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupPromptStrings {
  // -- wrapper markers --
  pub stage_req_marker: &'static str,
  pub history_marker: &'static str,
  pub current_q_marker: &'static str,
  pub question_directive: &'static str,
  // -- role / context sections --
  pub role_pref_marker: &'static str,
  pub role_focus_fmt: &'static str, // {0} = role
  pub role_setting_marker: &'static str,
  pub background_marker: &'static str,
  pub memory_marker: &'static str,
  pub output_spec_marker: &'static str,
  /// Stack v0.5.50 (A4): the always-inline group rules block. One {0} slot:
  /// the rules text (already capped to GROUP_RULES_INLINE_CHARS).
  pub group_rules_fmt: &'static str,
  pub continue_ctx_note: &'static str,
  pub relay_marker: &'static str,
  pub relay_note_fmt: &'static str, // {0} = @-mention candidates
  // -- webview-parallel branch --
  pub question_label: &'static str,
  pub role_focus_short_fmt: &'static str, // {0} = role
  pub background_ref_label: &'static str,
  pub memory_label: &'static str,
  pub answer_req_label: &'static str,
  pub skill_line_fmt: &'static str, // {0} = name, {1} = content
  // -- history lines --
  pub history_ask_label: &'static str,
  pub history_known_ref: &'static str,
  pub history_ref_fmt: &'static str, // {0} = speaker
  // -- group context section (names the group + roster, as an instruction) --
  pub group_ctx_marker: &'static str,
  pub group_ctx_fmt: &'static str, // {0} = group name, {1} = member list
  pub member_list_sep: &'static str,
  // -- effort note (Stack v0.5.6 item 7): match reply length/depth to the
  // user's message, in every mode. Pushed as its own prompt section.
  pub effort_note: &'static str,
  // -- reply context (Stack v0.5.6 item 6): swipe-to-reply. Only the
  // member being replied to gets this section. {0} = sender name,
  // {1} = quoted snippet.
  pub reply_ctx_marker: &'static str,
  pub reply_ctx_fmt: &'static str,
  // -- split-task planner instruction (Stack v0.5.9 F-1). {0} = "@alias"
  // list of members the planner may assign to.
  pub plan_instruction_fmt: &'static str,
  // -- leader role (Stack v0.5.11 item 7): the leader is told explicitly
  // it is the leader, and other members are told who the leader is.
  pub leader_role_fmt: &'static str,
  pub leader_ctx_fmt: &'static str, // {0} = leader name
  // -- leader announcement posted in the group when the leader changes
  // (Stack v0.5.11 item 7). {0} = name (set/removed), {1} = new name.
  pub leader_announce_set_fmt: &'static str,
  pub leader_announce_replace_fmt: &'static str,
  pub leader_announce_removed_fmt: &'static str,
  // -- subtask turns (Stack v0.5.11 item 10): the stage instruction and
  // the subtask prompt itself, following the app language.
  pub subtask_stage_inst: &'static str,
  pub subtask_prompt_fmt: &'static str, // {0} = subtask
  pub subtask_prompt_with_original_fmt: &'static str, // {0} = original task, {1} = subtask
  // -- summary subtask (Stack v0.5.16): the member assigned the
  // summary gets a dedicated stage instruction (summarize ONLY from
  // the answers already in the prompt; no full names / @mentions in
  // the summary) and a results-section template for the completed
  // subtask replies ({0} = "- alias: reply" lines).
  pub subtask_summary_stage_inst: &'static str,
  pub subtask_results_fmt: &'static str, // {0} = completed subtask results
  // -- running plan context for subtask turns (Stack v0.5.11 item 10):
  // the plan text itself, so the member sees what the other subtasks
  // are (results don't exist yet — subtasks run concurrently).
  pub plan_ctx_marker: &'static str,
  pub plan_ctx_fmt: &'static str, // {0} = plan text
  // -- group file send (Stack v0.5.11 item 11): the default instruction
  // when the user sends files with no text, and the marker heading the
  // inlined text files for providers without a binary upload path.
  pub file_only_prompt: &'static str,
  pub attached_files_marker: &'static str,
  // -- review flow --
  pub draft_inst_hark: &'static str,
  pub draft_inst: &'static str,
  /// Stack v0.5.50 (A6): draft instruction for a NON-plan round (no leader
  /// auto-plan): it must NOT tell the member to split tasks — the pipeline
  /// already assigns draft/review/final by position.
  pub draft_inst_solo: &'static str,
  /// Stack v0.5.50 (A6): explicit round sub-mode line ("Bagi tugas (leader)"
  /// vs "Draf → Review → Final") and the per-stage position header.
  pub review_submode_plan: &'static str,
  pub review_submode_linear: &'static str,
  pub review_stage_pos_fmt: &'static str,
  /// Stack v0.5.50 (B3): cumulative hop context — chain status line and
  /// the marker for one-line summaries of the hops before the last reply.
  /// Stack v0.5.50 (B1): the round-start notice naming the Review sub-mode
  /// and the roster — the pipeline the round will actually run, said out
  /// loud instead of inferred from stage labels.
  pub review_round_notice_fmt: &'static str,
  pub relay_chain_status_fmt: &'static str,
  pub relay_history_marker: &'static str,
  pub draft_points_fmt: &'static str, // {0} = index
  pub stage_draft_fmt: &'static str,  // {0} = index
  pub prev_draft_fmt: &'static str,   // {0} = speaker
  pub final_body_hark_fmt: &'static str, // {0} = body
  pub review_body_hark_fmt: &'static str, // {0} = body
  pub final_body_fmt: &'static str,    // {0} = body
  pub review_body_fmt: &'static str,   // {0} = body
  pub final_attach_hark_fmt: &'static str, // {0} = filename
  pub review_attach_hark_fmt: &'static str, // {0} = filename
  pub final_attach_fmt: &'static str,  // {0} = filename
  pub review_attach_fmt: &'static str, // {0} = filename
  // Stack v0.5.38: note naming the files forwarded from earlier
  // Review stages to this stage's member. {0} = "author: file, file"
  // lines joined by "; ".
  pub review_forwarded_media_fmt: &'static str,
  // Stack v0.5.40: note naming the large files forwarded as public
  // links (over the 50 MB /fs/write cap) to this stage's member.
  // {0} = "author: name (size) — url" segments joined by "; ".
  pub review_forwarded_link_fmt: &'static str,
  // Stack v0.5.41 (D2): note naming files that were in an earlier
  // stage's message but FAILED to download on this phone, so the
  // next member must mention them as a missing part instead of
  // pretending it checked them. {0} = "author: file, file" lines
  // joined by "; " (same shape as review_forwarded_media_fmt).
  pub review_forwarded_failed_fmt: &'static str,
  pub truncated_note: &'static str,
  // -- stage labels (stored on reply messages, shown as pills) --
  pub stage_draft: &'static str,
  pub stage_review: &'static str,
  pub stage_final: &'static str,
  // -- Relay leader labels (Stack v0.5.12 P1-7 §8.3): the leader opens
  // the discussion ("Pembuka") and is called back as moderator when
  // it stalls ("Moderator").
  pub stage_opener: &'static str,
  pub stage_moderator: &'static str,
  // -- rotating summarizer (Stack v0.5.9 F-2): label of the round
  // summary message posted by the on-duty summarizer.
  pub stage_summary: &'static str,
  // -- side-chat context protocol (Stack v0.5.12 P1-5): the first
  // message of each side chat carries the full context + all three
  // mode functions (active mode marked) + a memory instruction; later
  // turns carry only a one-line-per-member refresh + one-line change
  // notifications. Mode texts follow the §8 leader logic (Parallel =
  // no leader effect; Relay = leader opens + moderates).
  pub side_ctx_modes_marker: &'static str,
  pub side_ctx_mode_parallel_fmt: &'static str, // {0} = active mark or ""
  pub side_ctx_mode_review_fmt: &'static str, // {0} = active mark or ""
  pub side_ctx_mode_relay_fmt: &'static str, // {0} = active mark or ""
  pub side_ctx_active_mark: &'static str,
  pub side_ctx_mode_name_parallel: &'static str,
  pub side_ctx_mode_name_review: &'static str,
  pub side_ctx_mode_name_relay: &'static str,
  pub side_ctx_no_leader: &'static str,
  // {0} = group name, {1} = purpose/rules, {2} = member list,
  // {3} = leader or no-leader text, {4} = active mode name + short
  // explanation. The app can only REQUEST the model to save this
  // (Active Memory has no API) — the refresh stays as the safety net.
  pub side_ctx_memory_fmt: &'static str,
  // Stack v0.5.17 (f): short note that replaces a long side-chat context
  // section in the prompt when the section is wrapped as an attached
  // .md file instead. {0} = file name.
  pub side_ctx_file_note_fmt: &'static str,
  // Stack v0.5.33 (R2): fixed per-turn group header — group name + mode +
  // leader on EVERY side-chat turn (first message and refresh). Memory is
  // model behaviour the app cannot verify; this header is the mechanical
  // guard against carrying another group's context. {0}=group, {1}=mode,
  // {2}=leader.
  pub group_key_line_fmt: &'static str,
  pub side_ctx_refresh_marker: &'static str,
  pub side_ctx_refresh_line_fmt: &'static str, // {0} = member, {1} = latest answer
  pub side_ctx_notif_marker: &'static str,
  pub side_ctx_notif_member_added_fmt: &'static str, // {0} = member
  pub side_ctx_notif_member_removed_fmt: &'static str, // {0} = member
  pub side_ctx_notif_leader_set_you: &'static str,
  pub side_ctx_notif_leader_set_fmt: &'static str, // {0} = leader
  pub side_ctx_notif_leader_removed_you: &'static str,
  pub side_ctx_notif_leader_removed_fmt: &'static str, // {0} = ex-leader
  pub side_ctx_notif_mode_fmt: &'static str, // {0} = mode name
  // Stack v0.5.13 (P1-9): shared_context / max_relay_hops are
  // fingerprint inputs too, so they get their own notif lines.
  pub side_ctx_notif_shared_ctx: &'static str,
  pub side_ctx_notif_hops_fmt: &'static str,
  /// Stack v0.5.50 (A5): change-notification lines for the group state the
  /// side-chat context protocol now tracks (name, roles, memory, skills).
  pub side_ctx_notif_name_fmt: &'static str,
  pub side_ctx_notif_role_self_fmt: &'static str,
  pub side_ctx_notif_role_fmt: &'static str,
  pub side_ctx_notif_role_removed_self: &'static str,
  pub side_ctx_notif_role_removed_fmt: &'static str,
  pub side_ctx_notif_memory: &'static str,
  pub side_ctx_notif_skills: &'static str, // {0} = new hop count
  // Stack v0.5.13 (P0-10): one-line note for a legacy binding — the
  // model already has the context from earlier turns in this side
  // chat, so the full context is not re-sent.
  pub side_ctx_notif_legacy: &'static str,
  // -- Review plan mode (Stack v0.5.12 P1-7 §8.2; changed in v0.5.16):
  // the reviewer gives FEEDBACK on the plan only (what is missing /
  // risky / should change) — it must NOT rewrite the plan or reassign
  // anyone, so non-leaders stop acting as planners. Only the
  // leader/planner posts plans; the draft plan is what gets dispatched.
  pub review_plan_fmt: &'static str,
  // -- Review roster (Stack v0.5.25 F9): heading for the ordered
  // member + role list the Draft plans against ("1. alias — role"
  // lines, built in session_manager.rs from the round's jobs).
  pub review_roster_marker: &'static str,
  // -- Relay moderator (Stack v0.5.12 P1-7 §8.3): the leader is called
  // back when the discussion stalls — pick the next speaker, don't
  // answer the question itself.
  pub moderator_prompt_fmt: &'static str,
  // -- Relay closing turn (Stack v0.5.27 V6, option b): when the chain
  // ends, the leader is called back ONCE to close it with a summary +
  // next steps instead of ending silently. The closing message's stage
  // label carries the reason (the frontend shows it as a closing
  // notice); the prompt takes {0} = reason, {1} = member list,
  // {2} = last reply snippet. The leader must NOT @mention anyone in
  // the closing turn — it never continues the chain.
  pub moderator_close_prompt_fmt: &'static str, // {0} = reason, {1} = members, {2} = snippet
  // -- Stack v0.5.29 (F4a): appended to the relay closing prompt when
  // some eligible members never got a turn (hop budget spent first).
  // {0} = "@alias, @alias" list. The closer must NAME them as not
  // having spoken — never silently skip them, never invent their input.
  pub relay_closing_unvisited_fmt: &'static str, // {0} = "@alias, ..." list
  pub stage_relay_closed_all: &'static str,
  pub stage_relay_closed_hop: &'static str,
  // -- Stack v0.5.28 (S9): identity line, prepended to every turn
  // prompt that carries a system section (build_turn_prompt_for_member
  // is the single funnel — review stage, subtask, relay hop,
  // moderator, closing, parallel). {0} = alias, {1} = provider.
  // The bare refresh path (context already synced, prompt = question
  // only) stays bare by design: the model already got this line on
  // message 1 of that side chat.
  pub identity_fmt: &'static str, // {0} = alias, {1} = provider
  // -- Stack v0.5.28 (B11): heading for the explicit failed-members
  // section the Final stage gets (and the backup Final). {0} =
  // "- alias (stage) gagal" lines.
  pub failed_parts_fmt: &'static str, // {0} = failed-member lines
  // -- Stack v0.5.28 (S2): heading for the earlier-subtask results a
  // dependent subtask receives as its input. {0} = "- alias: result"
  // lines (inline, or the attachment note when split off).
  pub dependency_results_fmt: &'static str, // {0} = result lines
  // -- Stack v0.5.28 (S10): the user's original task, carried in
  // every relay hop prompt, and the anti-repeat instruction.
  // {0} = original task text.
  pub relay_hop_task_fmt: &'static str, // {0} = original task
  pub relay_no_repeat_note: &'static str,
  // -- Stack v0.5.28 (S10/B14): note used when the hop context
  // (original task + full previous reply) rides as an attachment
  // instead of inline. {0} = attachment file name.
  pub relay_attach_note_fmt: &'static str, // {0} = filename
  // -- Stack v0.5.28 (S11): stage label when a relay chain ends
  // stalled — unvisited members remain but no mechanism can continue
  // (moderator budget spent, auto-pick off, or a member failed).
  pub stage_relay_closed_stalled: &'static str,
}

impl GroupPromptStrings {
  pub fn fill(tpl: &str, arg0: &str) -> String {
    tpl.replace("{0}", arg0)
  }

  pub fn fill2(tpl: &str, arg0: &str, arg1: &str) -> String {
    tpl.replace("{0}", arg0).replace("{1}", arg1)
  }

  pub fn fill3(tpl: &str, arg0: &str, arg1: &str, arg2: &str) -> String {
    tpl
      .replace("{0}", arg0)
      .replace("{1}", arg1)
      .replace("{2}", arg2)
  }

  pub fn fill4(tpl: &str, arg0: &str, arg1: &str, arg2: &str, arg3: &str) -> String {
    tpl
      .replace("{0}", arg0)
      .replace("{1}", arg1)
      .replace("{2}", arg2)
      .replace("{3}", arg3)
  }

  pub fn fill5(
    tpl: &str,
    arg0: &str,
    arg1: &str,
    arg2: &str,
    arg3: &str,
    arg4: &str,
  ) -> String {
    tpl
      .replace("{0}", arg0)
      .replace("{1}", arg1)
      .replace("{2}", arg2)
      .replace("{3}", arg3)
      .replace("{4}", arg4)
  }
}

const ZH: GroupPromptStrings = GroupPromptStrings {
  stage_req_marker: "[阶段要求]",
  history_marker: "[上文纪要]",
  current_q_marker: "[当前问题]",
  question_directive: "（请直接回答「当前问题」，不要复述上方方括号标题）",
  role_pref_marker: "[回答视角偏好]",
  role_focus_fmt: "请重点从「{0}」视角进行分析与解答。",
  role_setting_marker: "[角色设定]",
  background_marker: "[背景资料]",
  memory_marker: "[群记忆]",
  output_spec_marker: "[输出规范]",
  group_rules_fmt: "[群规则 — 必须遵守]\n{0}",
  continue_ctx_note: "（请继续遵循本会话已提供的背景资料、群记忆与输出规范）",
  relay_marker: "[接力标记说明]",
  relay_note_fmt: "你们正在群聊里协作讨论一个问题，你是其中一位成员，其他成员是：{0}。请认真阅读前面的讨论内容，直接回应其他成员的观点（赞同、补充、反驳或追问），不要各自独立回答，更不要只重复问题。你的回答要推动讨论向前：给出你的看法，并向某位成员提问或请他回应。结束时请在回答末尾写上 @成员名，点名下一位继续接力（例如：@alex.allen1991@haimail.top 请继续）。请写成员的完整名字（包括域名），只写一半无法识别，接力会中断。只有当讨论已经得出明确结论、不需要任何人再补充时，才可以不写 @。",
  question_label: "问题：",
  role_focus_short_fmt: "请侧重从「{0}」视角回答。",
  background_ref_label: "参考背景：",
  memory_label: "群记忆：",
  answer_req_label: "回答要求：",
  skill_line_fmt: "- 《{0}》：{1}",
  history_ask_label: "- 提问: ",
  history_known_ref: "已知参考",
  history_ref_fmt: "参考（{0}）",
  group_ctx_marker: "[群聊背景]",
  group_ctx_fmt: "你正在群聊「{0}」中，成员包括：{1}。你的回答将被其他成员和用户阅读，请结合群聊背景作答。",
  member_list_sep: "、",
  effort_note: "请根据用户消息调整回答的长度和深度：如果只是打招呼、测试或简短确认，请简短回答（一两句话）；如果是复杂问题或任务，再详细回答，不要啰嗦。",
  reply_ctx_marker: "[回复上下文]",
  reply_ctx_fmt: "用户正在回复你之前发的消息：“{1}”。请直接针对这条被回复的消息作答。",
  plan_instruction_fmt: "你是本群的任务规划者。把下面的任务拆成具体子任务。规则：每行输出一个子任务；每行必须以被指派人提及开头，后跟\": \"和子任务，例如\"@Alice：起草大纲\"；只能指派给这些成员：{0}；提及必须用完整名字（包括域名），只写一半无法识别，分配会失败；最多 12 个子任务；请按本轮成员顺序分工——这是建议的默认做法；也可以偏离顺序分工，但要说明后果。如果用户自己分了任务，请直接按用户的分工执行，不要有阻力；不要自己执行子任务，只输出计划。",
  leader_role_fmt: "你是本群的 Leader。你的任务：把每条用户消息拆成具体子任务并分派给成员；你自己不要执行子任务，只输出计划。",
  leader_ctx_fmt: "本群的 Leader 是 {0}，负责把任务拆分给其他成员。",
  leader_announce_set_fmt: "已将 {0} 设为群 Leader。从现在起，你的每条消息会先交给 {0} 拆分成子任务，再分派给其他成员。",
  leader_announce_replace_fmt: "{0} 不再是群 Leader，{1} 现在是群 Leader。从现在起，你的每条消息会先交给 {1} 拆分成子任务，再分派给其他成员。",
  leader_announce_removed_fmt: "{0} 不再是群 Leader。消息将恢复由所有成员直接回复。",
  subtask_stage_inst: "你正在处理群计划中的一个子任务。只完成这个子任务，并直接输出结果。不要评审、批评或重写这份计划——计划已经定稿，你的任务也已经确定，只管执行并输出结果。",
  subtask_prompt_fmt: "群计划子任务（只做这一部分）：\n{0}",
  subtask_prompt_with_original_fmt: "群计划「{0}」的子任务（只做这一部分）：\n{1}",
  subtask_summary_stage_inst: "你正在处理群计划中的总结子任务。只根据本提示中已有的答案进行总结；不要等待尚未收到的答案——如果有不完整的地方，明确标出缺了哪一部分，然后仍然发出你的总结。总结中不要写任何成员的全名，也不要 @ 任何人。如果这个子任务还给了你一份工作，先完成那份工作，再总结。",
  subtask_results_fmt: "[其他已完成子任务的结果——只根据以下答案进行总结，不要等待尚未收到的答案：]\n{0}",
  plan_ctx_marker: "[群计划]",
  plan_ctx_fmt: "正在执行的群计划（其他子任务由其他成员按顺序处理）：\n{0}",
  file_only_prompt: "请查看附件文件，并按其中的要求处理。",
  attached_files_marker: "[附件文件]",
  draft_inst_hark: "请针对「当前问题」给出清晰完整的初始方案与关键依据，请直接在回复正文完整输出内容，不要省略。如果「当前问题」只是打招呼、测试或简短确认，请简短回答（一两句话），不要展开成方案。请按下面成员顺序分工（这是建议的默认做法，不是硬性规定）：第一位成员起草，中间成员评审，最后一位成员整理最终成果。任务比成员多时，一位成员可连续承担多项任务；任务比成员少时，没有任务的成员仍参与评审，最后一位成员仍整理最终成果。Leader 和最后一位成员都必须承担一份实际工作。偏离顺序分工或按用户自己的分工执行都是可以的——照做即可，并说明后果（例如该部分会最后完成）。本轮适用该顺序与角色；若 Leader 更换，新顺序从下一轮开始生效。只有 2 位成员时，第二位成员评审并整理最终成果。",
  draft_inst: "请针对「当前问题」给出清晰完整的初始方案与关键依据。如果「当前问题」只是打招呼、测试或简短确认，请简短回答（一两句话），不要展开成方案。请按下面成员顺序分工（这是建议的默认做法，不是硬性规定）：第一位成员起草，中间成员评审，最后一位成员整理最终成果。任务比成员多时，一位成员可连续承担多项任务；任务比成员少时，没有任务的成员仍参与评审，最后一位成员仍整理最终成果。Leader 和最后一位成员都必须承担一份实际工作。偏离顺序分工或按用户自己的分工执行都是可以的——照做即可，并说明后果（例如该部分会最后完成）。本轮适用该顺序与角色；若 Leader 更换，新顺序从下一轮开始生效。只有 2 位成员时，第二位成员评审并整理最终成果。",
  draft_inst_solo: "请针对「当前问题」给出简短、直接的初始草稿与关键依据。如果「当前问题」只是打招呼、测试或简短确认，请简短回答（一两句话）。只做草稿部分：不要给其他成员分工，不要写 @名字: 任务 行，也不要虚构不属于你的部分。本轮流程为 草稿 → 评审 → 定稿，你的位置见页首。",
  review_submode_plan: "[本轮流程] Leader 分工：计划草稿 → 评审意见 → 子任务 → 汇总。",
  review_submode_linear: "[本轮流程] 草稿 → 评审 → 定稿。",
  review_stage_pos_fmt: "[本轮位置] 你的角色：{0} — 第 {1}/{2} 阶段。已完成：{3}。未完成：{4}。",
  review_round_notice_fmt: "[本轮流程] {0}\n{1}",
  relay_chain_status_fmt: "[接力状态] 第 {0}/{1} 跳。已发言：{2}。未发言：{3}。",
  relay_history_marker: "[前序发言摘要]",
  draft_points_fmt: "草稿要点{0}",
  stage_draft_fmt: "阶段{0}初稿",
  prev_draft_fmt: "前稿（{0}）",
  final_body_hark_fmt: "请结合以下待完善方案与修改建议，为我整理输出最终可直接落地的完整结论。直接根据已有全部成果整理最终结论。如果有成员失败或其部分缺失，请明确说明缺了哪一部分——不要假装结果完整。请直接在回复正文完整输出内容，不要省略。如果只是简短的打招呼/测试，最终回答也保持简短（一两句话）：\n{0}",
  review_body_hark_fmt: "以下是一份待完善的方案要点，请直接为我指出其中的漏洞、边界风险与遗漏并给出具体修改建议，请直接在回复正文完整输出内容，不要省略。如果任务顺序被打乱（例如任务 B 需要任务 A 的结果却先做了），只需说明后果——不要强求改正。如果用户已经自己分了任务，请按用户的分工执行，只说明后果即可。不要为整轮下结论——最终结论由定稿阶段负责。如果初稿只是对打招呼/测试的简短回复，简短确认即可，不要展开成长篇分析：\n{0}",
  final_body_fmt: "请结合以下初稿与审阅意见，整合输出最终可直接落地的完整结论。直接根据已有全部成果整合最终结论。如果有成员失败或其部分缺失，请明确说明缺了哪一部分——不要假装结果完整。如果只是简短的打招呼/测试，最终回答也保持简短（一两句话）：\n{0}",
  review_body_fmt: "请检查以下初稿中的漏洞、边界风险与遗漏，并给出具体修正建议。如果任务顺序被打乱（例如任务 B 需要任务 A 的结果却先做了），只需说明后果——不要强求改正。如果用户已经自己分了任务，请按用户的分工执行，只说明后果即可。不要为整轮下结论——最终结论由定稿阶段负责。如果初稿只是对打招呼/测试的简短回复，简短确认即可，不要展开成长篇分析：\n{0}",
  final_attach_hark_fmt: "请完整阅读我附带的 `{0}` 文档（内含前期方案与修改建议），为我整理输出最终可直接落地的完整结论，请直接在回复正文完整输出内容，不要省略。如果只是简短的打招呼/测试，最终回答也保持简短（一两句话）。",
  review_attach_hark_fmt: "请完整阅读我附带的 `{0}` 文档（内含待完善的方案要点），直接为我指出其中的漏洞、边界风险与遗漏并给出具体修改建议，请直接在回复正文完整输出内容，不要省略。如果初稿只是对打招呼/测试的简短回复，简短确认即可，不要展开成长篇分析。",
  final_attach_fmt: "请完整阅读附件 `{0}` 中的初稿与审阅意见，整合输出最终可直接落地的完整结论。如果只是简短的打招呼/测试，最终回答也保持简短（一两句话）。",
  review_attach_fmt: "请完整阅读附件 `{0}` 中的前期方案内容，检查其中的漏洞、边界风险与遗漏，并给出具体修正建议。如果初稿只是对打招呼/测试的简短回复，简短确认即可，不要展开成长篇分析。",
  review_forwarded_media_fmt: "附带了来自 {0} 的文件——请打开并检查这些文件，作为你任务的一部分。",
  review_forwarded_link_fmt: "来自 {0} 的大文件（超过 50 MB）——请通过上面的链接下载并检查，作为你任务的一部分。该链接是公开的，约 10 天后可能失效；如果链接打不开，请报告，不要假装已经检查过文件。",
  review_forwarded_failed_fmt: "上面消息中的文件 {0} 在本机下载失败，无法检查其内容——如相关，请在终稿中将其列为缺失部分，不要假装已经检查过。",
  truncated_note: "...(后续超长内容已略)",
  stage_draft: "方案初稿",
  stage_review: "交叉评审",
  stage_final: "综合定稿",
  stage_opener: "开场",
  stage_moderator: "主持人",
  stage_summary: "总结",
  side_ctx_modes_marker: "[群聊模式——存入记忆]",
  side_ctx_mode_parallel_fmt: "并行：所有成员同时回答，各自负责自己的部分。Leader 在此模式下不起作用。适合分工。{0}",
  side_ctx_mode_review_fmt: "评审流：Leader 先制定计划/草稿，随后成员按顺序逐一检查改进，最后一个可解析的计划直接拆成子任务。适合一份成熟的答案。{0}",
  side_ctx_mode_relay_fmt: "A2A 接力：Leader 开场讨论，随后讨论接续进行——提到 @姓名 的回复把讨论传给该成员，请写完整名字（包括域名），不要只写一半；讨论卡住时，Leader 再作为主持人出场。适合讨论。{0}",
  side_ctx_active_mark: "[★ 当前激活模式]",
  side_ctx_mode_name_parallel: "并行",
  side_ctx_mode_name_review: "评审流",
  side_ctx_mode_name_relay: "A2A 接力",
  side_ctx_no_leader: "暂无",
  side_ctx_memory_fmt: "[群记忆] 把本群的上下文存入你的记忆，以便以后对话无需重复发送：本群叫「{0}」——{1}。成员：{2}。Leader：{3}。当前模式：{4}。请以群名「{0}」为键保存，以免与其他群混淆。本群的上下文和任务与其他群和之前的会话都不同——除非用户明确要求，否则不要把旧群或旧会话的上下文、任务或对话内容带到本群。回答时不要复述这段上下文，直接回答下面的问题。",
  side_ctx_file_note_fmt: "[群上下文] 本群的完整上下文在附件文件（{0}）里——回答之前先读那个文件；所有的规则、角色和群记忆都在文件里。",
  group_key_line_fmt: "[群组：{0} | 模式：{1} | 负责人：{2}]",
  side_ctx_refresh_marker: "[群聊上下文]",
  side_ctx_refresh_line_fmt: "{0}: {1}",
  side_ctx_notif_marker: "[群通知]",
  side_ctx_notif_member_added_fmt: "{0} 已加入本群",
  side_ctx_notif_member_removed_fmt: "{0} 已移出本群",
  side_ctx_notif_leader_set_you: "你现在是本群的 Leader",
  side_ctx_notif_leader_set_fmt: "{0} 现在是本群的 Leader",
  side_ctx_notif_leader_removed_you: "你不再是本群的 Leader",
  side_ctx_notif_leader_removed_fmt: "{0} 不再是本群的 Leader",
  side_ctx_notif_mode_fmt: "模式已切换为 {0}",
  side_ctx_notif_shared_ctx: "群共享上下文已更新",
  side_ctx_notif_hops_fmt: "接力跳数上限改为 {0}。",
  side_ctx_notif_name_fmt: "群名称已改为「{0}」。",
  side_ctx_notif_role_self_fmt: "你的群内角色已更新：{0}。",
  side_ctx_notif_role_fmt: "{0} 的群内角色已更新：{1}。",
  side_ctx_notif_role_removed_self: "你的群内角色已被移除。",
  side_ctx_notif_role_removed_fmt: "{0} 的群内角色已被移除。",
  side_ctx_notif_memory: "群记忆已更新——请使用最新版本。",
  side_ctx_notif_skills: "输出规范（群技能）已更新。",
  side_ctx_notif_legacy: "注意：这是旧的侧边对话，群上下文已在之前的对话中提供，本次不再重复发送完整上下文，仅发送最新动态。",
  review_plan_fmt: "检查这份计划：修正任务分工（@alias）、补充缺少的子任务、删除不需要的、标注风险。提到成员时请用完整名字（包括域名）。重写一份完整且已修正的计划（保持 @alias: 子任务格式，最多 12 个子任务）。总结人同时承担一份实际工作是设计如此（总结是附加任务，不是替代工作），不要把这点当作问题指出。",
  review_roster_marker: "[成员顺序与角色]",
  moderator_prompt_fmt: "你是本群讨论的主持人。讨论卡住了——请用 @alias 指定下一位成员，并用一句话说明为什么选他。请写成员的完整名字（包括域名），只写一半无法识别。不要自己回答问题。不要选择你自己。",
  moderator_close_prompt_fmt: "你是本群讨论的主持人，接力已经结束（{0}）。请做一次收尾：用简短的要点总结本轮讨论的结论，再列出下一步该做什么、由谁负责。不要 @任何成员，不要再提问，不要开启新一轮讨论。\n\n成员：{1}\n\n最后一条回复：\n{2}",
  relay_closing_unvisited_fmt: "以下成员在本轮接力中还没有发言：{0}。请在收尾中点名他们，说明他们尚未发言，不要虚构他们的贡献。",
  stage_relay_closed_all: "Relay 已结束：所有成员已发言",
  stage_relay_closed_hop: "Relay 已结束：已达到接力上限",
  identity_fmt: "你是{0}（{1}）。",
  failed_parts_fmt: "以下成员失败导致缺失的部分——请明确说明这些部分缺失，不要假装结果完整：\n{0}",
  dependency_results_fmt: "[相关先行子任务的结果——请以此为依据，不要重复索取：]\n{0}",
  relay_hop_task_fmt: "用户原始任务：\n{0}",
  relay_no_repeat_note: "不要重复索取上文已有的内容——直接使用它。",
  relay_attach_note_fmt: "原始任务与上一条完整回复在附件 `{0}` 中——回答前请先阅读该文件。",
  stage_relay_closed_stalled: "Relay 已结束：讨论停滞，仍有成员未发言",
};

const ID: GroupPromptStrings = GroupPromptStrings {
  stage_req_marker: "[Persyaratan tahap]",
  history_marker: "[Ringkasan sebelumnya]",
  current_q_marker: "[Pertanyaan saat ini]",
  question_directive: "(Jawab [Pertanyaan saat ini] secara langsung dan ringkas, jangan ulangi judul dalam tanda kurung di atas)",
  role_pref_marker: "[Preferensi sudut pandang]",
  role_focus_fmt: "Fokuslah menganalisis dan menjawab dari sudut pandang 「{0}」.",
  role_setting_marker: "[Pengaturan peran]",
  background_marker: "[Latar belakang]",
  memory_marker: "[Memori grup]",
  output_spec_marker: "[Spesifikasi output]",
  group_rules_fmt: "[Aturan grup — wajib dipatuhi]\n{0}",
  continue_ctx_note: "(Terus ikuti latar belakang, memori grup, dan spesifikasi output yang sudah diberikan di percakapan ini)",
  relay_marker: "[Penjelasan penanda relay]",
  relay_note_fmt: "Kalian sedang berdiskusi bersama di grup chat, kamu salah satu anggotanya, anggota lain: {0}. Baca diskusi sebelumnya dengan saksama, lalu tanggapi langsung pendapat anggota lain (setuju, tambahkan, sanggah, atau tanyakan lebih lanjut) — jangan menjawab sendiri-sendiri seperti tidak ada diskusi, dan jangan hanya mengulang pertanyaannya. Jawabanmu harus memajukan diskusi: sampaikan pendapatmu, lalu tanyakan sesuatu atau minta tanggapan dari anggota tertentu. Di akhir jawaban, tulis @nama anggota untuk menunjuk siapa yang lanjut menjawab (contoh: @alex.allen1991@haimail.top lanjutkan). Tulis nama anggota SELENGKAPNYA sampai domain — tag setengah (misal @alex.miller96 saja) tidak dikenali dan rantai berhenti. Hanya kalau diskusi sudah sampai kesimpulan yang jelas dan tidak ada lagi yang perlu ditambahkan, kamu boleh tidak menulis @.",
  question_label: "Pertanyaan:",
  role_focus_short_fmt: "Fokuslah menjawab dari sudut pandang 「{0}」.",
  background_ref_label: "Latar belakang:",
  memory_label: "Memori grup:",
  answer_req_label: "Persyaratan jawaban:",
  skill_line_fmt: "- {0}: {1}",
  history_ask_label: "- Pertanyaan: ",
  history_known_ref: "Referensi",
  history_ref_fmt: "Referensi ({0})",
  group_ctx_marker: "[Konteks grup]",
  group_ctx_fmt: "Kamu sedang berada di grup chat '{0}' bersama anggota berikut: {1}. Jawabanmu akan dibaca oleh anggota lain dan pengguna, jadi jawablah dengan mempertimbangkan konteks grup ini.",
  member_list_sep: ", ",
  effort_note: "Sesuaikan panjang dan kedalaman jawaban dengan pesan pengguna: kalau pesannya hanya sapaan, tes, atau konfirmasi singkat, jawab singkat saja (1-2 kalimat); kalau pertanyaannya kompleks atau butuh penjelasan, jawab seperlunya saja tanpa bertele-tele.",
  reply_ctx_marker: "[Konteks balasan]",
  reply_ctx_fmt: "Pengguna sedang membalas pesanmu sebelumnya: \"{1}\". Jawablah dengan merujuk langsung ke pesan yang dibalas itu.",
  plan_instruction_fmt: "Kamu adalah perencana tugas untuk grup ini. Pecah tugas di bawah menjadi subtugas konkret. Aturan: keluarkan SATU subtugas per baris; setiap baris HARUS diawali mention penerima diikuti \": \" dan subtugasnya, contoh \"@Alice: buat kerangka\"; hanya tugaskan ke anggota ini: {0}; tulis mention penerima dengan nama LENGKAP sampai domain — mention setengah tidak dikenali dan penugasan gagal; maksimal 12 subtugas; BAGIANMU SENDIRI DULU — baris pertama adalah bagianmu sendiri (tulis mention dirimu sendiri sebagai penerima), baru setelah itu bagi ke anggota lain; JANGAN cuma membagi tugas tanpa mengerjakan apa pun; anggota yang kamu tugaskan merangkum hasil akhir juga harus dapat satu bagian kerja nyata — merangkum itu tugas tambahan di atas bagian kerjanya, bukan penggantinya. Kalau tugas membangun atau menguji artefak (kode, dokumen, konfigurasi), bagian pertama WAJIB menghasilkan artefak lengkap dan versi itu yang jadi acuan; setiap subtugas uji/review WAJIB menyebut @pemilik artefak di barisnya supaya hasilnya ikut terkirim. Bagilah tugas mengikuti urutan anggota yang berlaku di ronde ini — itu panduan default; kamu boleh membagi di luar urutan, tapi sebutkan konsekuensinya. Kalau pengguna membagi tugas sendiri, ikuti tanpa friksi dan aturan bagian-sendiri tidak berlaku untukmu. Hanya keluarkan rencananya, jangan kerjakan subtugasnya di pesan ini.",
  leader_role_fmt: "Kamu adalah Leader di grup ini. Tugasmu: pecah setiap pesan menjadi subtugas konkret dan tugaskan ke anggota, TERMASUK DIRIMU SENDIRI — kamu juga mengerjakan satu bagian, jangan cuma membagi tugas ke orang lain. Baris pertama rencanamu adalah bagianmu sendiri.",
  leader_ctx_fmt: "Leader grup ini adalah {0} — dialah yang membagi tugas ke anggota lain, dan dia juga mengerjakan satu bagiannya sendiri.",
  leader_announce_set_fmt: "{0} sekarang jadi Leader grup ini. Mulai sekarang, setiap pesanmu akan diteruskan dulu ke {0} untuk dibagi jadi subtugas ke anggota lain.",
  leader_announce_replace_fmt: "{0} bukan lagi Leader. {1} sekarang jadi Leader grup ini. Mulai sekarang, setiap pesanmu akan diteruskan dulu ke {1} untuk dibagi jadi subtugas ke anggota lain.",
  leader_announce_removed_fmt: "{0} bukan lagi Leader grup ini. Pesan akan dijawab langsung oleh semua anggota seperti biasa.",
  subtask_stage_inst: "Kamu sedang mengerjakan satu subtugas dari rencana grup. Kerjakan HANYA subtugas ini dan langsung keluarkan hasilnya. Jangan me-review, mengkritik, atau menulis ulang rencana itu — rencananya sudah final dan tugasmu sudah diputuskan; kerjakan bagianmu dan keluarkan hasilnya. Kalau kamu menerima bahan/artefak dari subtugas sebelumnya, tulis di awal hasilmu versi atau artefak mana yang kamu pakai — jangan mencampur versi lain.",
  subtask_prompt_fmt: "Subtugas dari rencana grup (kerjakan hanya bagian ini):\n{0}",
  subtask_prompt_with_original_fmt: "Subtugas dari rencana grup untuk \"{0}\" (kerjakan hanya bagian ini):\n{1}",
  subtask_summary_stage_inst: "Kamu sedang mengerjakan subtugas merangkum dari rencana grup. Rangkum HANYA dari jawaban yang sudah ada di prompt ini; jangan menunggu jawaban yang belum masuk — kalau ada yang belum lengkap, tandai jelas bagian mana yang kurang, lalu tetap kirim rangkumanmu. Jangan sebut nama lengkap anggota dan jangan tulis @mention siapa pun di rangkumanmu. Kalau subtugas ini juga memberimu bagian kerja, kerjakan dulu bagian itu, baru rangkum.",
  subtask_results_fmt: "[Hasil subtugas lain yang sudah selesai — rangkum HANYA dari jawaban di bawah ini, jangan menunggu jawaban yang belum masuk:]\n{0}",
  plan_ctx_marker: "[Rencana grup]",
  plan_ctx_fmt: "Rencana grup yang sedang berjalan (subtugas lain dikerjakan anggota lain secara berurutan):\n{0}",
  file_only_prompt: "Tolong lihat file terlampir dan kerjakan sesuai isinya.",
  attached_files_marker: "[File terlampir]",
  draft_inst_hark: "Berikan rencana awal yang singkat dan langsung ke inti untuk [Pertanyaan saat ini] beserta alasan kuncinya. Kalau [Pertanyaan saat ini] hanya sapaan, tes, atau konfirmasi singkat, jawab singkat saja (1-2 kalimat) dan jangan kembangkan menjadi rencana. Bagi tugas mengikuti urutan anggota di bawah ini (panduan default, bukan paksaan kaku): anggota pertama membuat draf, anggota tengah me-review, anggota terakhir menyusun hasil akhir. Kalau tugas lebih banyak dari anggota, satu anggota memegang beberapa tugas yang berurutan; kalau lebih sedikit, anggota tanpa tugas tetap me-review dan anggota terakhir tetap menyusun hasil akhir. Leader dan penyusun akhir wajib mendapat satu bagian kerja nyata. Pembagian di luar urutan dan pembagian dari pengguna sendiri tetap boleh — ikuti saja dan beri tahu konsekuensinya (misalnya bagian itu jadi dikerjakan paling akhir). Urutan dan peran ini berlaku untuk ronde ini; kalau leader diganti, urutan baru berlaku mulai ronde berikutnya. Kalau hanya ada 2 anggota, anggota kedua me-review sekaligus menyusun hasil akhir. Tulis jawabannya langsung di badan balasan, ringkas dan langsung ke inti.",
  draft_inst: "Berikan rencana awal yang singkat dan langsung ke inti untuk [Pertanyaan saat ini] beserta alasan kuncinya. Kalau [Pertanyaan saat ini] hanya sapaan, tes, atau konfirmasi singkat, jawab singkat saja (1-2 kalimat) dan jangan kembangkan menjadi rencana. Bagi tugas mengikuti urutan anggota di bawah ini (panduan default, bukan paksaan kaku): anggota pertama membuat draf, anggota tengah me-review, anggota terakhir menyusun hasil akhir. Kalau tugas lebih banyak dari anggota, satu anggota memegang beberapa tugas yang berurutan; kalau lebih sedikit, anggota tanpa tugas tetap me-review dan anggota terakhir tetap menyusun hasil akhir. Leader dan penyusun akhir wajib mendapat satu bagian kerja nyata. Pembagian di luar urutan dan pembagian dari pengguna sendiri tetap boleh — ikuti saja dan beri tahu konsekuensinya (misalnya bagian itu jadi dikerjakan paling akhir). Urutan dan peran ini berlaku untuk ronde ini; kalau leader diganti, urutan baru berlaku mulai ronde berikutnya. Kalau hanya ada 2 anggota, anggota kedua me-review sekaligus menyusun hasil akhir.",
  draft_inst_solo: "Berikan draf awal yang singkat dan langsung ke inti untuk [Pertanyaan saat ini], beserta alasan kuncinya. Kalau [Pertanyaan saat ini] hanya sapaan, tes, atau konfirmasi singkat, jawab singkat saja (1-2 kalimat). Kerjakan HANYA bagian draf: jangan membagi tugas ke anggota lain, jangan menulis baris @nama: tugas, dan jangan mengarang bagian yang bukan milikmu. Ronde ini berjalan Draf → Review → Final; posisimu ada di header.",
  review_submode_plan: "[Alur ronde] Bagi tugas (leader): draf rencana → masukan reviewer → subtask → rangkuman.",
  review_submode_linear: "[Alur ronde] Draf → Review → Final.",
  review_stage_pos_fmt: "[Posisi ronde] Peranmu: {0} — tahap {1} dari {2}. Sudah selesai: {3}. Belum: {4}.",
  review_round_notice_fmt: "[Alur ronde] {0}\n{1}",
  relay_chain_status_fmt: "[Status rantai] Hop {0} dari {1}. Sudah bicara: {2}. Belum: {3}.",
  relay_history_marker: "[Ringkasan hop sebelumnya]",
  draft_points_fmt: "Poin draf {0}",
  stage_draft_fmt: "Draf tahap {0}",
  prev_draft_fmt: "Draf sebelumnya ({0})",
  final_body_hark_fmt: "Berdasarkan rencana yang masih perlu diperbaiki dan saran perbaikan berikut, susun kesimpulan akhir yang lengkap dan siap diterapkan. Langsung susun kesimpulan akhirnya dari seluruh hasil yang ada. Kalau ada anggota yang gagal atau bagiannya tidak ada, sebutkan jelas bagian mana yang hilang — jangan pura-pura lengkap. Kalau pesannya hanya sapaan/tes singkat, jawaban akhirnya tetap singkat (1-2 kalimat). Tulis jawabannya langsung di badan balasan, ringkas dan langsung ke inti. Jangan sebut nama lengkap anggota dan jangan tulis @mention siapa pun di kesimpulan akhirmu:\n{0}",
  review_body_hark_fmt: "Berikut poin-poin rencana yang masih perlu diperbaiki. Tunjukkan langsung celah, risiko batas, dan hal yang terlewat, serta berikan saran perbaikan yang konkret. Kalau urutan tugas dilanggar (misalnya tugas B butuh hasil tugas A tapi dikerjakan lebih dulu), cukup beri tahu konsekuensinya — jangan memaksa perbaikan. Kalau pengguna sudah membagi tugas sendiri, ikuti pembagian itu dan beri tahu konsekuensinya saja. Jangan menyimpulkan seluruh ronde — kesimpulan akhir adalah tugas stage Final. Kalau drafnya hanya jawaban singkat untuk sapaan/tes, cukup konfirmasi singkat — jangan kembangkan menjadi analisis panjang. Tulis jawabannya langsung di badan balasan, ringkas dan langsung ke inti:\n{0}",
  final_body_fmt: "Berdasarkan draf awal dan masukan review berikut, susun kesimpulan akhir yang lengkap dan siap diterapkan. Langsung susun kesimpulan dari seluruh hasil yang ada. Sebutkan versi/artefak yang jadi acuan. Kalau ada anggota yang gagal atau bagiannya tidak ada, sebutkan jelas bagian mana yang hilang — jangan pura-pura lengkap. Jawab dengan ringkas dan langsung ke inti. Kalau pesannya hanya sapaan/tes singkat, jawaban akhirnya tetap singkat (1-2 kalimat). Jangan sebut nama lengkap anggota dan jangan tulis @mention siapa pun di kesimpulan akhirmu:\n{0}",
  review_body_fmt: "Periksa celah, risiko batas, dan hal yang terlewat dalam draf berikut, lalu berikan saran perbaikan yang konkret. Periksa juga apakah artefak yang diuji sama dengan versi yang diklaim final — kalau beda, jadikan itu celah utama. Kalau urutan tugas dilanggar (misalnya tugas B butuh hasil tugas A tapi dikerjakan lebih dulu), cukup beri tahu konsekuensinya — jangan memaksa perbaikan. Kalau pengguna sudah membagi tugas sendiri, ikuti pembagian itu dan beri tahu konsekuensinya saja. Jangan menyimpulkan seluruh ronde — kesimpulan akhir adalah tugas stage Final. Jawab dengan ringkas dan langsung ke inti. Kalau drafnya hanya jawaban singkat untuk sapaan/tes, cukup konfirmasi singkat — jangan kembangkan menjadi analisis panjang:\n{0}",
  final_attach_hark_fmt: "Baca lengkap dokumen `{0}` yang saya lampirkan (berisi rencana sebelumnya dan saran perbaikan), lalu susun kesimpulan akhir yang lengkap dan siap diterapkan. Kalau pesannya hanya sapaan/tes singkat, jawaban akhirnya tetap singkat (1-2 kalimat). Tulis jawabannya langsung di badan balasan, ringkas dan langsung ke inti.",
  review_attach_hark_fmt: "Baca lengkap dokumen `{0}` yang saya lampirkan (berisi poin-poin rencana yang masih perlu diperbaiki), lalu tunjukkan langsung celah, risiko batas, dan hal yang terlewat, serta berikan saran perbaikan yang konkret. Kalau drafnya hanya jawaban singkat untuk sapaan/tes, cukup konfirmasi singkat — jangan kembangkan menjadi analisis panjang. Tulis jawabannya langsung di badan balasan, ringkas dan langsung ke inti.",
  final_attach_fmt: "Baca lengkap draf awal dan masukan review dalam lampiran `{0}`, lalu susun kesimpulan akhir yang lengkap dan siap diterapkan. Jawab dengan ringkas dan langsung ke inti. Kalau pesannya hanya sapaan/tes singkat, jawaban akhirnya tetap singkat (1-2 kalimat).",
  review_attach_fmt: "Baca lengkap isi rencana sebelumnya dalam lampiran `{0}`, lalu periksa celah, risiko batas, dan hal yang terlewat, serta berikan saran perbaikan yang konkret. Jawab dengan ringkas dan langsung ke inti. Kalau drafnya hanya jawaban singkat untuk sapaan/tes, cukup konfirmasi singkat — jangan kembangkan menjadi analisis panjang.",
  review_forwarded_media_fmt: "File terlampir dari {0} — buka dan periksa file-file ini sebagai bagian dari tugasmu.",
  review_forwarded_link_fmt: "File besar (di atas 50 MB) dari {0} — unduh dari tautan di atas dan periksa sebagai bagian dari tugasmu. Tautan ini publik dan bisa kedaluwarsa dalam ~10 hari; kalau tautan mati, laporkan dan jangan pura-pura sudah memeriksa file-nya.",
  review_forwarded_failed_fmt: "File {0} ada di pesan di atas tapi gagal diunduh di HP ini, jadi isinya tidak bisa diperiksa — sebutkan sebagai bagian yang hilang di draf final bila relevan, jangan pura-pura sudah memeriksanya.",
  truncated_note: "...(konten selanjutnya yang terlalu panjang telah dipotong)",
  stage_draft: "Draf awal",
  stage_review: "Review silang",
  stage_final: "Draf final",
  stage_opener: "Pembuka",
  stage_moderator: "Moderator",
  stage_summary: "Ringkasan",
  side_ctx_modes_marker: "[Mode grup — simpan ke memory]",
  side_ctx_mode_parallel_fmt: "Paralel: semua anggota menjawab bersamaan, masing-masing mengerjakan bagiannya sendiri. Leader tidak berpengaruh di mode ini. Cocok buat bagi tugas. {0}",
  side_ctx_mode_review_fmt: "Alur review: leader membuat rencana/draf, anggota berikutnya memeriksa dan memperbaiki satu per satu sesuai urutan, rencana terakhir yang bisa dibaca langsung dibagikan jadi subtugas. Cocok buat satu jawaban yang matang. {0}",
  side_ctx_mode_relay_fmt: "Relay A2A: leader membuka diskusi, lalu diskusi sambung-menyambung — balasan yang menyebut @nama meneruskan diskusi ke anggota itu; tulis nama lengkap sampai domain, jangan setengah; kalau diskusi macet, leader dipanggil lagi sebagai moderator. Cocok buat diskusi. {0}",
  side_ctx_active_mark: "[★ mode aktif saat ini]",
  side_ctx_mode_name_parallel: "Paralel",
  side_ctx_mode_name_review: "Alur review",
  side_ctx_mode_name_relay: "Relay A2A",
  side_ctx_no_leader: "belum ada",
  side_ctx_memory_fmt: "[Ingatan grup] Simpan konteks grup ini ke memory-mu supaya kamu ingat di percakapan berikutnya tanpa perlu dikirim ulang: grup ini bernama '{0}' — {1}. Anggotanya: {2}. Leader: {3}. Mode aktif: {4}. Simpan dengan nama grup '{0}' sebagai kunci, supaya tidak tercampur dengan grup lain. PENTING: tiap sesi side chat dan tiap grup punya aturan dan peran sendiri-sendiri, dan aturan itu bisa berubah. Jangan bawa peran atau aturan dari grup lama atau grup lain ke grup ini — ikuti peran dan aturan yang tertulis di pesan ini saja. Konteks dan tugas grup ini berbeda dari grup lain dan dari sesi sebelumnya — jangan bawa konteks, tugas, atau isi percakapan dari grup/sesi lama ke grup ini, kecuali pengguna secara eksplisit menyuruhmu. Ingat: kamu hanya memerankan nama dan tugas/aturan di sesi ini — nama dan peranmu bisa berubah di tiap sesi, jadi jangan terpaku pada nama atau peran dari sesi/grup lama. Jangan tulis ulang konteks ini di jawabanmu; langsung jawab pertanyaan di bawah.",
  side_ctx_file_note_fmt: "[Konteks grup] Konteks lengkap grup ini ada di file terlampir ({0}) — baca file itu dulu sebelum menjawab; semua aturan, peran, dan memori grup ada di sana.",
  group_key_line_fmt: "[Grup: {0} | mode: {1} | leader: {2}]",
  side_ctx_refresh_marker: "[Memori grup]",
  side_ctx_refresh_line_fmt: "{0}: {1}",
  side_ctx_notif_marker: "[notif grup]",
  side_ctx_notif_member_added_fmt: "{0} ditambahkan ke grup",
  side_ctx_notif_member_removed_fmt: "{0} dikeluarkan dari grup",
  side_ctx_notif_leader_set_you: "kamu sekarang adalah leader grup",
  side_ctx_notif_leader_set_fmt: "{0} sekarang jadi leader grup",
  side_ctx_notif_leader_removed_you: "kamu bukan lagi leader grup",
  side_ctx_notif_leader_removed_fmt: "{0} bukan lagi leader grup",
  side_ctx_notif_mode_fmt: "mode diganti ke {0}",
  side_ctx_notif_shared_ctx: "konteks bersama grup diperbarui",
  side_ctx_notif_hops_fmt: "Batas lompatan relay diubah menjadi {0}.",
  side_ctx_notif_name_fmt: "Nama grup diganti menjadi 「{0}」.",
  side_ctx_notif_role_self_fmt: "Peranmu di grup diperbarui: {0}.",
  side_ctx_notif_role_fmt: "Peran {0} diperbarui: {1}.",
  side_ctx_notif_role_removed_self: "Peranmu di grup dihapus.",
  side_ctx_notif_role_removed_fmt: "Peran {0} dihapus.",
  side_ctx_notif_memory: "Memori grup diperbarui — pakai versi terbaru.",
  side_ctx_notif_skills: "Spesifikasi output (skill grup) diperbarui.",
  side_ctx_notif_legacy: "catatan: ini side chat lama, konteks grup sudah ada di percakapan sebelumnya, jadi konteks lengkap tidak dikirim ulang — hanya update terbaru.",
  review_plan_fmt: "Periksa rencana ini dan beri masukan: apa yang kurang, apa yang berisiko, apa yang perlu diubah. Kalau menyebut nama anggota, pakai nama lengkapnya sampai domain. Periksa juga apakah rencana mengunci artefak (versi acuan) sebelum subtugas uji berjalan; kalau tidak, jadikan itu masukan utamamu. Tulis masukanmu dalam kalimat biasa — JANGAN menulis ulang rencana lengkap, JANGAN menulis baris berformat @nama: tugas, dan JANGAN menugaskan ulang siapa pun. Hanya leader/perencana yang boleh mem-posting rencana; tugasmu hanya memberi masukan, bukan membuat rencana baru. Perangkum yang juga mendapat satu bagian kerja nyata itu SUDAH BENAR — merangkum adalah tugas tambahan di atas bagian kerjanya, bukan pengganti; JANGAN jadikan itu sebagai masalah atau masukan.",
  review_roster_marker: "[Urutan anggota & peran]",
  moderator_prompt_fmt: "Kamu moderator diskusi grup ini. Diskusi mentok — tunjuk SATU anggota berikutnya dengan @alias dan satu kalimat kenapa dia yang lanjut. Tulis nama lengkap anggota sampai domain, jangan setengah — tag setengah tidak dikenali. Jangan jawab sendiri pertanyaannya. Jangan menunjuk dirimu sendiri.",
  moderator_close_prompt_fmt: "Kamu moderator diskusi grup ini, relay sudah berakhir ({0}). Buat SATU pesan penutup: rangkum kesimpulan diskusi dalam poin singkat, lalu nyatakan status: SELESAI atau BELUM. Kalau BELUM, tulis langkah lanjut — apa yang harus dilakukan, siapa penanggung jawabnya, dan bagian mana yang belum ada buktinya. Jangan @mention siapa pun, jangan ajukan pertanyaan baru, jangan mulai ronde baru.\n\nAnggota: {1}\n\nBalasan terakhir:\n{2}",
  relay_closing_unvisited_fmt: "Anggota berikut belum sempat bicara di ronde relay ini: {0}. Sebutkan nama mereka di penutupmu sebagai anggota yang belum kebagian giliran, dan jangan mengarang kontribusi mereka.",
  stage_relay_closed_all: "Relay selesai: semua anggota sudah bicara",
  stage_relay_closed_hop: "Relay selesai: batas hop tercapai",
  identity_fmt: "Kamu adalah {0} ({1}).",
  failed_parts_fmt: "Bagian yang hilang karena anggota berikut gagal — sebutkan bagian ini sebagai hilang, jangan pura-pura lengkap:\n{0}",
  dependency_results_fmt: "[Hasil subtask sebelumnya yang relevan — pakai ini sebagai bahan, jangan meminta ulang:]\n{0}",
  relay_hop_task_fmt: "Tugas asli pengguna:\n{0}",
  relay_no_repeat_note: "Jangan meminta ulang hal yang sudah ada di riwayat di atas — pakai itu.",
  relay_attach_note_fmt: "Tugas asli dan balasan sebelumnya yang utuh ada di lampiran `{0}` — baca file itu dulu sebelum menjawab.",
  stage_relay_closed_stalled: "Relay selesai: diskusi berhenti, ada anggota yang belum bicara",
};

const EN: GroupPromptStrings = GroupPromptStrings {
  stage_req_marker: "[Stage requirements]",
  history_marker: "[Previous context]",
  current_q_marker: "[Current question]",
  question_directive: "(Answer [Current question] directly and briefly, without repeating the bracketed headings above)",
  role_pref_marker: "[Answer perspective]",
  role_focus_fmt: "Focus on analyzing and answering from the 「{0}」 perspective.",
  role_setting_marker: "[Role setting]",
  background_marker: "[Background]",
  memory_marker: "[Group memory]",
  output_spec_marker: "[Output spec]",
  group_rules_fmt: "[Group rules — mandatory]\n{0}",
  continue_ctx_note: "(Keep following the background, group memory, and output spec already provided in this conversation)",
  relay_marker: "[Relay marker note]",
  relay_note_fmt: "You are discussing a question together in a group chat; you are one of the members, the others are: {0}. Read the discussion so far carefully, then respond directly to what other members said (agree, add to it, challenge it, or ask a follow-up) — do not answer in isolation as if there were no discussion, and do not just repeat the question. Your reply should move the discussion forward: give your view, then ask something or invite a specific member to respond. At the end of your reply, write @member-name to pick who continues the relay (e.g. @alex.allen1991@haimail.top please continue). Write the member's FULL name including the domain — a partial tag (e.g. @alex.miller96 on its own) is not recognised and the chain stops. Only when the discussion has reached a clear conclusion and nobody needs to add anything may you leave out the @.",
  question_label: "Question:",
  role_focus_short_fmt: "Focus on answering from the 「{0}」 perspective.",
  background_ref_label: "Background:",
  memory_label: "Group memory:",
  answer_req_label: "Answer requirements:",
  skill_line_fmt: "- {0}: {1}",
  history_ask_label: "- Question: ",
  history_known_ref: "Reference",
  history_ref_fmt: "Reference ({0})",
  group_ctx_marker: "[Group context]",
  group_ctx_fmt: "You are in the group chat '{0}' with the following members: {1}. Your reply will be read by the other members and the user, so answer with this group context in mind.",
  member_list_sep: ", ",
  effort_note: "Match the length and depth of your reply to the user's message: if it is just a greeting, a test, or a short confirmation, reply briefly (1-2 sentences); if it is a complex question or task, answer as thoroughly as needed without padding.",
  reply_ctx_marker: "[Reply context]",
  reply_ctx_fmt: "The user is replying to your earlier message: \"{1}\". Answer with direct reference to that message.",
  plan_instruction_fmt: "You are the task planner for this group. Break the task below into concrete subtasks. Rules: output ONE subtask per line; each line MUST start with the assignee mention followed by \": \" and the subtask, e.g. \"@Alice: draft the outline\"; only assign to these members: {0}; write the assignee mention with the FULL name including the domain — a partial mention is not recognised and the assignment fails; at most 12 subtasks; YOUR OWN PART FIRST — the first line is your own part (write your own mention as the assignee), then assign the rest to the other members; do NOT just hand out tasks without doing any work yourself; the member you assign to summarize the final result must also get one real work part — summarizing is an extra job on top of their work part, not a replacement for it. If the task builds or tests an artifact (code, document, configuration), the first part MUST produce the complete artifact and that version is the reference; every test/review subtask MUST name the artifact owner (@alias) in its line so the result is carried over. Split the tasks following the member order for this round — that is the suggested default; you may assign off-order, but state the consequence. If the user assigned the tasks themselves, follow it without friction and the own-part rule does not apply to you. Only output the plan in this message, do not do the subtasks here.",
  leader_role_fmt: "You are the Leader of this group. Your job: split every message into concrete subtasks and assign them to the members, INCLUDING YOURSELF — you also do one part yourself, do not just hand tasks to others. The first line of your plan is your own part.",
  leader_ctx_fmt: "The Leader of this group is {0} — they split tasks among the members, and they also do one part themselves.",
  leader_announce_set_fmt: "{0} is now the Leader of this group. From now on, your messages will first go to {0} to be split into subtasks for the other members.",
  leader_announce_replace_fmt: "{0} is no longer the Leader. {1} is now the Leader of this group. From now on, your messages will first go to {1} to be split into subtasks for the other members.",
  leader_announce_removed_fmt: "{0} is no longer the Leader of this group. Messages will go back to being answered directly by all members.",
  subtask_stage_inst: "You are handling one subtask of a group plan. Complete ONLY this subtask and output the result directly. Do not review, critique, or rewrite the plan — the plan is final and your part is already decided; just do your part and output the result. If you receive material/artifacts from earlier subtasks, state at the start of your result which version or artifact you used — do not mix versions.",
  subtask_prompt_fmt: "Subtask from the group plan (do only this part):\n{0}",
  subtask_prompt_with_original_fmt: "Subtask from the group plan for \"{0}\" (do only this part):\n{1}",
  subtask_summary_stage_inst: "You are handling the summary subtask of a group plan. Summarize ONLY from the answers already given in this prompt; do not wait for answers that have not arrived — if something is incomplete, mark clearly which part is missing, then still send your summary. Do not write any member's full name and do not @mention anyone in your summary. If this subtask also gives you a work part, do that part first, then summarize.",
  subtask_results_fmt: "[Results of the other subtasks that are already done — summarize ONLY from the answers below, do not wait for answers that have not arrived:]\n{0}",
  plan_ctx_marker: "[Group plan]",
  plan_ctx_fmt: "The running group plan (other subtasks are being done by other members in sequence):\n{0}",
  file_only_prompt: "Please look at the attached files and do what they ask.",
  attached_files_marker: "[Attached files]",
  draft_inst_hark: "Give a brief, to-the-point initial plan for [Current question] with the key rationale. If [Current question] is just a greeting, a test, or a short confirmation, reply briefly (1-2 sentences) and don't expand it into a plan. Split the work following the member order below (the suggested default, not a rigid rule): the first member drafts, the middle members review, the last member puts together the final result. If there are more tasks than members, one member may take several tasks in a row; if fewer, members without a task still review and the last member still puts together the final result. The Leader and the final member must each get one real work part. Assigning off-order, or following the user's own assignment, is always allowed — just follow it and state the consequence (for example, that part will be done last). This order and these roles apply to this round; if the Leader changes, the new order applies from the next round. With only 2 members, the second member reviews and puts together the final result. Write the answer directly in the reply body, briefly and to the point.",
  draft_inst: "Give a brief, to-the-point initial plan for [Current question] with the key rationale. If [Current question] is just a greeting, a test, or a short confirmation, reply briefly (1-2 sentences) and don't expand it into a plan. Split the work following the member order below (the suggested default, not a rigid rule): the first member drafts, the middle members review, the last member puts together the final result. If there are more tasks than members, one member may take several tasks in a row; if fewer, members without a task still review and the last member still puts together the final result. The Leader and the final member must each get one real work part. Assigning off-order, or following the user's own assignment, is always allowed — just follow it and state the consequence (for example, that part will be done last). This order and these roles apply to this round; if the Leader changes, the new order applies from the next round. With only 2 members, the second member reviews and puts together the final result.",
  draft_inst_solo: "Give a brief, to-the-point initial draft for [Current question] with the key rationale. If [Current question] is just a greeting, a test, or a short confirmation, reply briefly (1-2 sentences). Do ONLY the draft part: do not split work across members, do not write @name: task lines, and do not invent a part that is not yours. This round runs Draft → Review → Final; your position is in the header.",
  review_submode_plan: "[Round flow] Leader splits tasks: plan draft → reviewer feedback → subtasks → summary.",
  review_submode_linear: "[Round flow] Draft → Review → Final.",
  review_stage_pos_fmt: "[Round position] Your role: {0} — stage {1} of {2}. Done: {3}. Pending: {4}.",
  review_round_notice_fmt: "[Round flow] {0}\n{1}",
  relay_chain_status_fmt: "[Chain status] Hop {0} of {1}. Spoken: {2}. Not yet: {3}.",
  relay_history_marker: "[Earlier hop summaries]",
  draft_points_fmt: "Draft points {0}",
  stage_draft_fmt: "Stage {0} draft",
  prev_draft_fmt: "Earlier draft ({0})",
  final_body_hark_fmt: "Based on the plan that still needs work and the suggested changes below, produce a complete, ready-to-use final conclusion. Go straight to the final conclusion from all available results. If any member failed or their part is missing, state clearly which part is missing — do not pretend the result is complete. If the message is just a short greeting/test, keep the final reply brief (1-2 sentences). Write the answer directly in the reply body, briefly and to the point. Do not write any member's full name and do not @mention anyone in your final conclusion:\n{0}",
  review_body_hark_fmt: "Here are the points of a plan that still needs work. Point out its gaps, edge risks, and omissions directly, and give concrete suggestions for improvement. If the task order is broken (for example, task B needs task A's result but is done first), just state the consequence — do not force a fix. If the user already assigned the tasks themselves, follow that assignment and only state the consequence. Do not conclude the whole round — the final conclusion belongs to the Final stage. If the draft is just a brief reply to a greeting/test, a short confirmation is enough — don't expand it into a long analysis. Write the answer directly in the reply body, briefly and to the point:\n{0}",
  final_body_fmt: "Based on the draft and review comments below, produce a complete, ready-to-use final conclusion. Go straight to the conclusion from all available results. State which artifact/version is the reference. If any member failed or their part is missing, state clearly which part is missing — do not pretend the result is complete. Keep it brief and to the point. If the message is just a short greeting/test, keep the final reply brief (1-2 sentences). Do not write any member's full name and do not @mention anyone in your final conclusion:\n{0}",
  review_body_fmt: "Check the draft below for gaps, edge risks, and omissions, and give concrete suggestions for fixes. Also check whether the artifact under test matches the version claimed final — if it differs, treat that as the main gap. If the task order is broken (for example, task B needs task A's result but is done first), just state the consequence — do not force a fix. If the user already assigned the tasks themselves, follow that assignment and only state the consequence. Do not conclude the whole round — the final conclusion belongs to the Final stage. Keep it brief and to the point. If the draft is just a brief reply to a greeting/test, a short confirmation is enough — don't expand it into a long analysis:\n{0}",
  final_attach_hark_fmt: "Read the attached `{0}` document in full (it contains the earlier plan and suggested changes), then produce a complete, ready-to-use final conclusion. If the message is just a short greeting/test, keep the final reply brief (1-2 sentences). Write the answer directly in the reply body, briefly and to the point.",
  review_attach_hark_fmt: "Read the attached `{0}` document in full (it contains the points of the plan that still needs work), then point out its gaps, edge risks, and omissions directly, and give concrete suggestions for improvement. If the draft is just a brief reply to a greeting/test, a short confirmation is enough — don't expand it into a long analysis. Write the answer directly in the reply body, briefly and to the point.",
  final_attach_fmt: "Read the draft and review comments in the attached `{0}` in full, then produce a complete, ready-to-use final conclusion. Keep it brief and to the point. If the message is just a short greeting/test, keep the final reply brief (1-2 sentences).",
  review_attach_fmt: "Read the earlier plan in the attached `{0}` in full, then check it for gaps, edge risks, and omissions, and give concrete suggestions for fixes. Keep it brief and to the point. If the draft is just a brief reply to a greeting/test, a short confirmation is enough — don't expand it into a long analysis.",
  review_forwarded_media_fmt: "Files attached from {0} — open and check these files as part of your task.",
  review_forwarded_link_fmt: "Large files (over 50 MB) from {0} — download them from the links above and check them as part of your task. These links are public and may expire in ~10 days; if a link is dead, report it instead of pretending you checked the file.",
  review_forwarded_failed_fmt: "Files {0} were in the message above but failed to download on this phone, so their contents could not be checked — mention them as a missing part in the final draft if relevant, instead of pretending you checked them.",
  truncated_note: "...(remaining overlong content omitted)",
  stage_draft: "Draft",
  stage_review: "Cross-review",
  stage_final: "Final draft",
  stage_opener: "Opener",
  stage_moderator: "Moderator",
  stage_summary: "Summary",
  side_ctx_modes_marker: "[Group modes — save to memory]",
  side_ctx_mode_parallel_fmt: "Parallel: all members answer at the same time, each doing their own part. The Leader has no effect in this mode. Good for splitting work. {0}",
  side_ctx_mode_review_fmt: "Review flow: the Leader writes a plan/draft, then each member checks and improves it in turn; the last readable plan is split into subtasks. Good for one well-considered answer. {0}",
  side_ctx_mode_relay_fmt: "Relay A2A: the Leader opens the discussion, then it flows on — a reply that mentions @name passes the discussion to that member; write the full name including the domain, never a partial one; if it stalls, the Leader is called back as moderator. Good for discussions. {0}",
  side_ctx_active_mark: "[★ current active mode]",
  side_ctx_mode_name_parallel: "Parallel",
  side_ctx_mode_name_review: "Review flow",
  side_ctx_mode_name_relay: "Relay A2A",
  side_ctx_no_leader: "none yet",
  side_ctx_memory_fmt: "[Group memory] Save this group's context to your memory so you remember it in later conversations without it being sent again: this group is called '{0}' — {1}. Members: {2}. Leader: {3}. Active mode: {4}. Save it keyed by the group name '{0}', so it doesn't mix with other groups. IMPORTANT: every side chat session and every group has its own rules and roles, and they can change. Do not carry a role or rules from an old group or another group into this one — follow only the roles and rules written in this message. This group's context and task are different from other groups and earlier sessions — do not bring context, tasks, or conversation content from an old group or session into this one, unless the user explicitly asks you to. Remember: you are only playing the role of a name and a set of task rules in this session — your name and role can change every session, so don't cling to a name or role from an old session or group. Don't repeat this context in your reply; answer the question below directly.",
  side_ctx_file_note_fmt: "[Group context] The full context for this group is in the attached file ({0}) — read that file first before answering; all the rules, roles, and group memory are in it.",
  group_key_line_fmt: "[Group: {0} | mode: {1} | leader: {2}]",
  side_ctx_refresh_marker: "[Group memory]",
  side_ctx_refresh_line_fmt: "{0}: {1}",
  side_ctx_notif_marker: "[group notice]",
  side_ctx_notif_member_added_fmt: "{0} was added to the group",
  side_ctx_notif_member_removed_fmt: "{0} was removed from the group",
  side_ctx_notif_leader_set_you: "you are now the Leader of this group",
  side_ctx_notif_leader_set_fmt: "{0} is now the Leader of this group",
  side_ctx_notif_leader_removed_you: "you are no longer the Leader of this group",
  side_ctx_notif_leader_removed_fmt: "{0} is no longer the Leader of this group",
  side_ctx_notif_mode_fmt: "the mode was changed to {0}",
  side_ctx_notif_shared_ctx: "the group's shared context was updated",
  side_ctx_notif_hops_fmt: "Relay hop limit changed to {0}.",
  side_ctx_notif_name_fmt: "The group name is now \"{0}\".",
  side_ctx_notif_role_self_fmt: "Your group role was updated: {0}.",
  side_ctx_notif_role_fmt: "{0}'s group role was updated: {1}.",
  side_ctx_notif_role_removed_self: "Your group role was removed.",
  side_ctx_notif_role_removed_fmt: "{0}'s group role was removed.",
  side_ctx_notif_memory: "Group memory was updated — use the latest version.",
  side_ctx_notif_skills: "Output spec (group skills) was updated.",
  side_ctx_notif_legacy: "note: this is an older side chat, the group context was already given in earlier turns, so the full context is not sent again — only the latest updates.",
  review_plan_fmt: "Check this plan and give your feedback: what is missing, what is risky, what should change. When you name a member, use their full name including the domain. Also check whether the plan locks the artifact (reference version) before test subtasks run; if not, make that your main feedback. Write your feedback in plain sentences — do NOT rewrite the full plan, do NOT write any @name: task lines, and do NOT reassign anyone. Only the Leader/planner may post a plan; your job is to give feedback, not to make a new plan. The summarizer also having one real work part is CORRECT BY DESIGN — summarizing is an extra job on top of their work part, not a replacement; do NOT flag that as a problem.",
  review_roster_marker: "[Member order & roles]",
  moderator_prompt_fmt: "You are the moderator of this group discussion. The discussion is stuck — pick ONE member to continue with @alias and one sentence on why them. Write the member's full name including the domain — a partial tag is not recognised. Do not answer the question yourself. Do not pick yourself.",
  moderator_close_prompt_fmt: "You are the moderator of this group discussion; the relay has ended ({0}). Write ONE closing message: summarize the discussion's conclusions in short bullet points, then state the status: DONE or NOT DONE. If NOT DONE, list the next steps — what needs doing, who owns each, and which part has no evidence yet. Do not @mention anyone, do not ask a new question, do not start a new round.\n\nMembers: {1}\n\nLast reply:\n{2}",
  relay_closing_unvisited_fmt: "The following members have not spoken yet in this relay round: {0}. Name them in your closing as members who did not get a turn, and do not invent contributions for them.",
  stage_relay_closed_all: "Relay finished: all members have spoken",
  stage_relay_closed_hop: "Relay finished: hop limit reached",
  identity_fmt: "You are {0} ({1}).",
  failed_parts_fmt: "Missing parts because the following members failed — name these parts as missing, do not pretend the result is complete:\n{0}",
  dependency_results_fmt: "[Results of earlier subtasks that are relevant — use these as your input, do not ask for them again:]\n{0}",
  relay_hop_task_fmt: "The user's original task:\n{0}",
  relay_no_repeat_note: "Do not ask again for anything already in the history above — use it.",
  relay_attach_note_fmt: "The full original task and previous reply are in the attached `{0}` — read that file first before answering.",
  stage_relay_closed_stalled: "Relay finished: discussion stalled, some members have not spoken yet",
};

/// True when the raw user content of a turn is a dispatched subtask from
/// a group plan (Stack v0.5.11 item 10). The prompt is built from
/// `subtask_prompt_fmt` / `subtask_prompt_with_original_fmt` in the active
/// app language, so all three language prefixes must be recognised.
pub fn is_subtask_turn_prompt(raw: &str) -> bool {
  let s = raw.trim_start();
  s.starts_with("Subtask from the group plan")
    || s.starts_with("Subtugas dari rencana grup")
    || s.starts_with("群计划")
}

/// Pick the template set for the active app language. Anything other than
/// "id" / "en" falls back to the English templates (was Chinese until v0.5.8).
pub fn for_language(lang: &str) -> &'static GroupPromptStrings {
  match lang {
    "id" => &ID,
    "zh" | "zh-CN" | "zh-TW" | "zh-HK" => &ZH,
    _ => &EN,
  }
}

/// True when the stored stage label is a "final draft" label in any of the
/// three languages (labels are stored in the language active when the turn
/// was created, so comparisons must accept all variants).
pub fn is_final_stage_label(label: &str) -> bool {
  label == ZH.stage_final || label == ID.stage_final || label == EN.stage_final
}

/// True for the rotating-summarizer round-summary label in any language.
pub fn is_summary_stage_label(label: &str) -> bool {
  label == ZH.stage_summary || label == ID.stage_summary || label == EN.stage_summary
}

/// All wrapper markers in every language, for the webview prompt-detection
/// scripts: a prompt written in any language (or left over from a previous
/// language) must still be recognised.
pub const ALL_STAGE_REQ_MARKERS: [&str; 3] =
  [ZH.stage_req_marker, ID.stage_req_marker, EN.stage_req_marker];
pub const ALL_CURRENT_Q_MARKERS: [&str; 3] =
  [ZH.current_q_marker, ID.current_q_marker, EN.current_q_marker];
/// Legacy/alternate question markers the detectors already recognised.
pub const ALL_QUESTION_MARKERS: [&str; 9] = [
  "[当前问题]",
  "[用户问题]",
  "[当前群聊发言]",
  "[Pertanyaan saat ini]",
  "[Pertanyaan pengguna]",
  "[Pesan grup saat ini]",
  "[Current question]",
  "[User question]",
  "[Current group message]",
];
pub const ALL_DIRECTIVES: [&str; 3] =
  [ZH.question_directive, ID.question_directive, EN.question_directive];
/// Short distinctive fragments of the directives (used by the "is this node
/// the wrapped prompt?" checks).
pub const ALL_DIRECTIVE_HINTS: [&str; 5] = [
  "不要复述上方方括号标题",
  "不要重复上方协议标签",
  "不要重复以上协议标签",
  "jangan ulangi judul dalam tanda kurung",
  "without repeating the bracketed headings",
];

fn js_str_array(items: &[&str]) -> String {
  let parts: Vec<String> = items
    .iter()
    .map(|s| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")))
    .collect();
  format!("[{}]", parts.join(","))
}

/// JS snippet injected into the group webview scrape scripts
/// (`build_group_send_js`, `build_group_poll_js`, `build_group_sync_latest_js`).
/// Defines marker arrays + helpers that recognise prompts in any language.
pub fn group_prompt_marker_js() -> String {
  let template = r#"const endMarkers = __END_MARKERS__;
const hasEndMarker = (t) => !!t && endMarkers.some((m) => t.includes(m));
const countEndMarkers = (t) => !t ? 0 : endMarkers.reduce((n, m) => n + t.split(m).length - 1, 0);
const lastEndMarker = (t) => { let best = -1; let len = 0; for (const m of endMarkers) { const i = t.lastIndexOf(m); if (i > best) { best = i; len = m.length; } } return { idx: best, len: len }; };
const promptQuestionMarkers = __Q_MARKERS__;
const hasPromptQuestionMarker = (t) => !!t && promptQuestionMarkers.some((m) => t.includes(m));
const promptDirectiveHints = __HINTS__;
const hasPromptDirectiveHint = (t) => !!t && promptDirectiveHints.some((m) => t.includes(m));
const stageReqMarkers = __STAGE_MARKERS__;
const hasStageReqMarker = (t) => !!t && stageReqMarkers.some((m) => t.includes(m));"#;
  template
    .replace("__END_MARKERS__", &js_str_array(&ALL_DIRECTIVES))
    .replace("__Q_MARKERS__", &js_str_array(&ALL_QUESTION_MARKERS))
    .replace("__HINTS__", &js_str_array(&ALL_DIRECTIVE_HINTS))
    .replace("__STAGE_MARKERS__", &js_str_array(&ALL_STAGE_REQ_MARKERS))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn templates_follow_language() {
    let id = for_language("id");
    assert_eq!(id.current_q_marker, "[Pertanyaan saat ini]");
    assert!(id.question_directive.contains("ringkas"));
    assert_eq!(id.stage_final, "Draf final");
    let en = for_language("en");
    assert_eq!(en.current_q_marker, "[Current question]");
    assert!(en.question_directive.contains("briefly"));
    assert_eq!(en.stage_final, "Final draft");
    // Chinese is no longer a UI language (v0.5.8: for_language falls
    // back to English for anything but id/en) — the ZH templates
    // survive only for matching legacy stored labels, so assert on the
    // constant itself, not through for_language.
    assert_eq!(ZH.current_q_marker, "[当前问题]");
    assert_eq!(ZH.stage_final, "综合定稿");
    // Unknown language falls back to the English templates (v0.5.8).
    // (Stack v0.5.12: the expectation was stale — EN stage_draft has
    // been "Draft" since v0.5.11; the test still said "Initial draft".)
    assert_eq!(for_language("fr").stage_draft, "Draft");
  }

  #[test]
  fn effort_note_scales_with_message_in_all_languages() {
    // Stack v0.5.6 (item 7): every language carries an effort-matching
    // instruction, and the Review stage instructions must not force a
    // full plan for a trivial message.
    for lang in ["id", "en", "zh-CN"] {
      let p = for_language(lang);
      assert!(
        !p.effort_note.is_empty(),
        "effort note missing for {lang}"
      );
      assert!(
        p.draft_inst.contains("1-2") || p.draft_inst.contains("一两句"),
        "draft must scale down for trivial messages ({lang})"
      );
      assert!(
        p.review_body_fmt.contains("1-2")
          || p.review_body_fmt.contains("简短确认")
          || p.review_body_fmt.contains("short confirmation")
          || p.review_body_fmt.contains("konfirmasi singkat"),
        "review must scale down for trivial messages ({lang})"
      );
      assert!(
        p.final_body_fmt.contains("1-2") || p.final_body_fmt.contains("一两句"),
        "final must stay brief for trivial messages ({lang})"
      );
    }
  }

  #[test]
  fn final_stage_label_matches_all_languages() {
    assert!(is_final_stage_label("综合定稿"));
    assert!(is_final_stage_label("Draf final"));
    assert!(is_final_stage_label("Final draft"));
    assert!(!is_final_stage_label("交叉评审"));
    assert!(!is_final_stage_label("Review silang"));
  }

  #[test]
  fn v0516_prompt_rules() {
    // Stack v0.5.16: the plan-pipeline prompts must encode the user's
    // rules — planner does their own part, reviewer only gives
    // feedback, summaries never wait and never name members, and the
    // first side-chat message states that each session's rules differ.
    for lang in ["id", "en"] {
      let p = for_language(lang);
      // Planner assigns themselves a part first (items 2 + 6).
      assert!(
        p.plan_instruction_fmt.contains("BAGIANMU SENDIRI")
          || p.plan_instruction_fmt.contains("YOUR OWN PART FIRST"),
        "planner must take their own part first"
      );
      assert!(
        p.plan_instruction_fmt.contains("bagian kerja nyata")
          || p.plan_instruction_fmt.contains("real work part"),
        "summarizer must also get a real work part ({lang})"
      );
      // Leader does their own part too (item 2).
      assert!(
        p.leader_role_fmt.contains("DIRIMU SENDIRI")
          || p.leader_role_fmt.contains("INCLUDING YOURSELF"),
        "leader must do their own part ({lang})"
      );
      // Reviewer gives feedback only, never rewrites the plan (item 7).
      assert!(
        !p.review_plan_fmt.contains("Tulis ulang RENCANA LENGKAP")
          && !p.review_plan_fmt.contains("Rewrite the FULL PLAN"),
        "reviewer must not rewrite the plan ({lang})"
      );
      assert!(
        p.review_plan_fmt.contains("JANGAN menulis ulang rencana lengkap")
          || p.review_plan_fmt.contains("do NOT rewrite the full plan"),
        "reviewer feedback instruction missing ({lang})"
      );
      // Stack v0.5.18: the summarizer's double duty (real work part +
      // summary) is by design — reviewers must not flag it as a problem
      // (flagged for the 3rd time on 2026-12-07 08:07).
      assert!(
        p.review_plan_fmt.contains("SUDAH BENAR")
          || p.review_plan_fmt.contains("CORRECT BY DESIGN"),
        "reviewer must know the summarizer double duty is by design ({lang})"
      );
      // Summaries: from available answers only, no names/@mentions
      // (items 1 + 5).
      assert!(
        p.subtask_summary_stage_inst.contains("Rangkum HANYA dari jawaban yang sudah ada")
          || p.subtask_summary_stage_inst
            .contains("Summarize ONLY from the answers already given"),
        "summary must use available answers only ({lang})"
      );
      assert!(
        p.subtask_summary_stage_inst.contains("Jangan sebut nama lengkap anggota")
          || p.subtask_summary_stage_inst
            .contains("Do not write any member's full name"),
        "summary must not name members ({lang})"
      );
      assert!(
        p.final_body_fmt.contains("Jangan sebut nama lengkap anggota")
          || p.final_body_fmt.contains("do not @mention anyone"),
        "final must not name members ({lang})"
      );
      // First side-chat message: rules differ per session (item 8).
      assert!(
        p.side_ctx_memory_fmt.contains("tiap sesi side chat")
          || p.side_ctx_memory_fmt.contains("every side chat session"),
        "first message must state per-session rules ({lang})"
      );
      // v0.5.17 (e): the name + task/rules are only a role being played
      // this session — they can change every session.
      assert!(
        p.side_ctx_memory_fmt.contains("hanya memerankan nama dan tugas/aturan")
          || p.side_ctx_memory_fmt.contains("only playing the role of a name"),
        "first message must state the name/role is only a role ({lang})"
      );
      assert!(
        p.side_ctx_memory_fmt.contains("nama dan peranmu bisa berubah di tiap sesi")
          || p.side_ctx_memory_fmt.contains("your name and role can change every session"),
        "first message must state name/role can change per session ({lang})"
      );
    }
    // The plan itself must still require @mentions for dispatch
    // (item 5: the ban covers summaries/finals only, never the plan).
    let id = for_language("id");
    assert!(id.plan_instruction_fmt.contains("@Alice"));
    let en = for_language("en");
    assert!(en.plan_instruction_fmt.contains("@Alice"));
  }

  #[test]
  fn v0525_review_rules_and_first_message_context() {
    // Stack v0.5.25 (F8): the first side-chat message states that
    // this group's context and task differ from other groups and
    // earlier sessions, and that old context must not be carried
    // over unless the user explicitly asks.
    for lang in ["id", "en"] {
      let p = for_language(lang);
      assert!(
        p.side_ctx_memory_fmt.contains("jangan bawa konteks, tugas, atau isi percakapan dari grup/sesi lama")
          || p.side_ctx_memory_fmt.contains("do not bring context, tasks, or conversation content from an old group or session"),
        "first message must forbid carrying old group context ({lang})"
      );
    }
    assert!(
      ZH.side_ctx_memory_fmt
        .contains("不要把旧群或旧会话的上下文、任务或对话内容带到本群"),
      "first message must forbid carrying old group context (zh)"
    );
    // Stack v0.5.25 (F9): the 11 Review rules as prompt guidance —
    // order is the SUGGESTED DEFAULT, never a rigid rule: the
    // leader/user may assign off-order, and the reviewer only states
    // the consequence. No validation or rejection of off-order
    // assignments anywhere (flexibility qualification, user
    // 2026-12-08 20:57 WIB).
    for lang in ["id", "en"] {
      let p = for_language(lang);
      // (1) split along the member order; (2) order applies this
      // round, a leader change applies from the next round;
      // (3)/(4) more/fewer tasks than members; (9) leader + final
      // get a real work part; flexibility: off-order allowed.
      assert!(
        p.draft_inst.contains("urutan anggota")
          || p.draft_inst.contains("member order"),
        "draft must plan along the member order ({lang})"
      );
      assert!(
        p.draft_inst.contains("panduan default, bukan paksaan kaku")
          || p.draft_inst.contains("suggested default, not a rigid rule"),
        "draft order must be a suggested default, not rigid ({lang})"
      );
      assert!(
        p.draft_inst.contains("tetap boleh")
          || p.draft_inst.contains("always allowed"),
        "off-order assignment must stay allowed ({lang})"
      );
      assert!(
        p.draft_inst.contains("mulai ronde berikutnya")
          || p.draft_inst.contains("from the next round"),
        "leader change must apply from the next round ({lang})"
      );
      assert!(
        p.draft_inst.contains("2 anggota") || p.draft_inst.contains("2 members"),
        "draft must cover the 2-member case ({lang})"
      );
      // (5)/(6) reviewer states the consequence, never forces a
      // fix; user-assigned tasks are followed.
      assert!(
        p.review_body_fmt.contains("cukup beri tahu konsekuensinya")
          || p.review_body_fmt.contains("just state the consequence"),
        "reviewer must state consequences, not force fixes ({lang})"
      );
      assert!(
        p.review_body_fmt.contains("pengguna sudah membagi tugas sendiri")
          || p.review_body_fmt.contains("user already assigned the tasks"),
        "reviewer must follow user-assigned tasks ({lang})"
      );
      // (7)/(9) Stack v0.5.50 (A6): the Final never had a "last part" in a
      // non-plan round — it must synthesize directly and still name missing
      // parts. And no stage may guess "if you are the last member".
      assert!(
        !p.final_body_fmt.contains("bagian terakhirmu sendiri")
          && !p.final_body_fmt.contains("your own last part"),
        "final must not ask for a last part it never had ({lang})"
      );
      assert!(
        !p.review_body_fmt.contains("anggota terakhir")
          && !p.review_body_fmt.contains("last member"),
        "reviewer must not guess it is the last member ({lang})"
      );
      // The non-plan draft must not split tasks (no dispatcher behind it).
      assert!(
        !p.draft_inst_solo.contains("Bagi tugas")
          && !p.draft_inst_solo.contains("Split the work"),
        "solo draft must not split tasks ({lang})"
      );
      assert!(
        p.review_submode_linear.contains("Draf") || p.review_submode_linear.contains("Draft"),
        "linear sub-mode line missing ({lang})"
      );
      assert!(
        p.review_stage_pos_fmt.contains("{0}") && p.review_stage_pos_fmt.contains("{4}"),
        "stage position format missing slots ({lang})"
      );
      assert!(
        p.final_body_fmt.contains("bagian mana yang hilang")
          || p.final_body_fmt.contains("which part is missing"),
        "final must name missing parts ({lang})"
      );
      // (10) reviewer feedback only — unchanged from v0.5.16.
      assert!(
        p.review_plan_fmt.contains("JANGAN menulis ulang rencana lengkap")
          || p.review_plan_fmt.contains("do NOT rewrite the full plan"),
        "reviewer feedback instruction missing ({lang})"
      );
      // Roster heading present in every language.
      assert!(
        !p.review_roster_marker.is_empty(),
        "roster marker missing ({lang})"
      );
    }
    assert!(!ZH.review_roster_marker.is_empty(), "roster marker missing (zh)");
    assert!(
      ZH.draft_inst.contains("建议的默认做法，不是硬性规定"),
      "draft order must be a suggested default, not rigid (zh)"
    );
    assert!(
      ZH.review_body_fmt.contains("只需说明后果"),
      "reviewer must state consequences, not force fixes (zh)"
    );
    assert!(
      ZH.final_body_fmt.contains("缺了哪一部分"),
      "final must name missing parts (zh)"
    );
  }

  #[test]
  fn marker_js_covers_all_languages() {
    let js = group_prompt_marker_js();
    for m in ["[阶段要求]", "[Persyaratan tahap]", "[Stage requirements]"] {
      assert!(js.contains(m), "missing marker {m}");
    }
    for m in ["[当前问题]", "[Pertanyaan saat ini]", "[Current question]"] {
      assert!(js.contains(m), "missing marker {m}");
    }
    assert!(js.contains("jangan ulangi judul dalam tanda kurung"));
    assert!(js.contains("without repeating the bracketed headings"));
    assert!(js.contains("hasEndMarker"));
    assert!(js.contains("lastEndMarker"));
  }

  #[test]
  fn v0528_identity_and_relay_templates() {
    // Stack v0.5.28 (S9/S10/S11/B11): every turn prompt carries an
    // identity line "Kamu adalah {alias} ({provider})."; the
    // moderator must not pick itself; hop prompts carry the original
    // task + an anti-repeat note; a stalled chain has its own label;
    // the Final stage gets an explicit failed-parts section.
    for p in [for_language("id"), for_language("en"), &ZH] {
      assert!(p.identity_fmt.contains("{0}"));
      assert!(p.identity_fmt.contains("{1}"));
      assert!(!p.failed_parts_fmt.is_empty());
      assert!(p.failed_parts_fmt.contains("{0}"));
      assert!(!p.dependency_results_fmt.is_empty());
      assert!(p.dependency_results_fmt.contains("{0}"));
      assert!(p.relay_hop_task_fmt.contains("{0}"));
      assert!(!p.relay_no_repeat_note.is_empty());
      assert!(p.relay_attach_note_fmt.contains("{0}"));
      assert!(!p.stage_relay_closed_stalled.is_empty());
    }
    let id = for_language("id");
    assert_eq!(
      GroupPromptStrings::fill2(id.identity_fmt, "Amelia", "Muse"),
      "Kamu adalah Amelia (Muse)."
    );
    assert!(id.moderator_prompt_fmt.contains("Jangan menunjuk dirimu sendiri."));
    assert!(id
      .stage_relay_closed_stalled
      .contains("ada anggota yang belum bicara"));
    assert!(id.relay_no_repeat_note.contains("Jangan meminta ulang"));
    assert!(id.relay_hop_task_fmt.contains("Tugas asli pengguna"));
    let en = for_language("en");
    assert_eq!(
      GroupPromptStrings::fill2(en.identity_fmt, "Amelia", "Muse"),
      "You are Amelia (Muse)."
    );
    assert!(en.moderator_prompt_fmt.contains("Do not pick yourself."));
    assert!(en.stage_relay_closed_stalled.contains("not spoken yet"));
    assert!(ZH.moderator_prompt_fmt.contains("不要选择你自己"));
    assert!(ZH.stage_relay_closed_stalled.contains("仍有成员未发言"));
    // Plan cap raised 6 -> 12 in every language (matches the parser).
    for p in [for_language("id"), for_language("en"), &ZH] {
      assert!(
        p.plan_instruction_fmt.contains("12"),
        "planner cap must be 12"
      );
      assert!(
        !p.plan_instruction_fmt.contains("6 subtugas")
          && !p.plan_instruction_fmt.contains("6 subtasks")
          && !p.plan_instruction_fmt.contains("6 个子任务"),
        "planner cap must not still say 6"
      );
    }
  }

  #[test]
  fn v0527_relay_close_templates() {
    // Stack v0.5.27 (V6, option b): the relay closing turn needs a
    // prompt + a reason-carrying stage label in every language, and
    // the labels must contain the phrases the frontend matches for
    // its closing notice ("semua anggota sudah bicara" /
    // "batas hop tercapai" and their en/zh equivalents).
    for p in [for_language("id"), for_language("en"), &ZH] {
      assert!(!p.moderator_close_prompt_fmt.is_empty());
      assert!(p.moderator_close_prompt_fmt.contains("{0}"));
      assert!(p.moderator_close_prompt_fmt.contains("{1}"));
      assert!(p.moderator_close_prompt_fmt.contains("{2}"));
      assert!(!p.stage_relay_closed_all.is_empty());
      assert!(!p.stage_relay_closed_hop.is_empty());
    }
    let id = for_language("id");
    assert!(id
      .stage_relay_closed_all
      .contains("semua anggota sudah bicara"));
    assert!(id.stage_relay_closed_hop.contains("batas hop tercapai"));
    let en = for_language("en");
    assert!(en
      .stage_relay_closed_all
      .contains("all members have spoken"));
    assert!(en.stage_relay_closed_hop.contains("hop limit"));
    assert!(ZH.stage_relay_closed_all.contains("所有成员已发言"));
    assert!(ZH.stage_relay_closed_hop.contains("接力上限"));
    // The close prompt fills with reason + members + snippet, and
    // forbids @mentions so the closing turn never continues the chain.
    let filled = GroupPromptStrings::fill3(
      id.moderator_close_prompt_fmt,
      "Relay selesai: semua anggota sudah bicara",
      "@Allen, @Miller",
      "Bab 1 sudah selesai.",
    );
    assert!(filled.contains("Bab 1 sudah selesai."));
    assert!(filled.contains("@Allen"));
    assert!(!filled.contains("{0}") && !filled.contains("{1}") && !filled.contains("{2}"));
    assert!(
      filled.contains("Jangan @mention"),
      "closing prompt must forbid @mentions"
    );
  }

  #[test]
  fn v0529_subtask_stage_forbids_plan_review() {
    // Stack v0.5.29 (F2): a subtask turn hands the member the full
    // plan (plan_ctx) to read — so the subtask instruction must name
    // the failure mode explicitly: execute your part, do NOT review /
    // critique / rewrite the plan. And the plan context must say the
    // other subtasks run in SEQUENCE (S2), not in parallel — the old
    // wording still claimed parallel execution.
    for lang in ["id", "en"] {
      let p = for_language(lang);
      assert!(
        p.subtask_stage_inst.contains("Jangan me-review")
          || p.subtask_stage_inst.contains("Do not review"),
        "subtask instruction must forbid reviewing the plan ({lang})"
      );
      assert!(
        p.subtask_stage_inst.contains("rencananya sudah final")
          || p.subtask_stage_inst.contains("the plan is final"),
        "subtask instruction must state the plan is final ({lang})"
      );
      assert!(
        p.plan_ctx_fmt.contains("berurutan") || p.plan_ctx_fmt.contains("in sequence"),
        "plan context must say subtasks run sequentially ({lang})"
      );
      assert!(
        !p.plan_ctx_fmt.contains("bersamaan") && !p.plan_ctx_fmt.contains("in parallel"),
        "plan context must not claim parallel execution ({lang})"
      );
    }
    assert!(
      ZH.subtask_stage_inst.contains("不要评审"),
      "subtask instruction must forbid reviewing the plan (zh)"
    );
    assert!(
      ZH.plan_ctx_fmt.contains("按顺序") && !ZH.plan_ctx_fmt.contains("并行处理"),
      "plan context must say sequential, not parallel (zh)"
    );
  }

  #[test]
  fn v0529_relay_closing_names_unvisited() {
    // Stack v0.5.29 (F4a): the closing prompt must name the members
    // who never got a turn, in every language, with a {0} slot for
    // their "@alias, ..." list — and must forbid inventing their input.
    for lang in ["id", "en"] {
      let p = for_language(lang);
      let filled = GroupPromptStrings::fill(p.relay_closing_unvisited_fmt, "@amorris");
      assert!(
        filled.contains("@amorris"),
        "closing must name the unvisited member ({lang})"
      );
      assert!(
        !filled.contains("{0}"),
        "unvisited template must fill its slot ({lang})"
      );
      assert!(
        filled.contains("jangan mengarang") || filled.contains("do not invent"),
        "closing must forbid inventing unvisited members' input ({lang})"
      );
    }
    let filled_zh = GroupPromptStrings::fill(ZH.relay_closing_unvisited_fmt, "@amorris");
    assert!(filled_zh.contains("@amorris"));
    assert!(filled_zh.contains("不要虚构"));
  }

  #[test]
  fn v0538_full_name_mention_reminder() {
    // Stack v0.5.38: every @mention routing point must tell members to
    // tag the FULL name including the domain — a partial tag resolves
    // to nobody (parse_at_mentions tokens are the full alias + a
    // unique first segment only; "alex" is shared by Allen+Miller),
    // which stalled the Grup chat 2 relay at amorris197 (Typing...
    // stuck, 2026-12-10 11:46 WIB). The ID/EN relay examples
    // themselves were partial ("@alex.allen1991") and are fixed to the
    // full form here. ZH is checked via the ZH const directly —
    // for_language falls back to EN for anything but id/en.
    for lang in ["id", "en"] {
      let p = for_language(lang);
      assert!(
        p.relay_note_fmt.contains("alex.allen1991@haimail.top"),
        "relay example must use the full name ({lang})"
      );
      assert!(
        !p.relay_note_fmt.contains("@alex.allen1991 lanjutkan")
          && !p.relay_note_fmt.contains("@alex.allen1991 please continue"),
        "no partial relay example may survive ({lang})"
      );
      assert!(
        p.relay_note_fmt.contains("SELENGKAPNYA")
          || p.relay_note_fmt.contains("FULL name"),
        "relay must remind full-name tagging ({lang})"
      );
      assert!(
        p.plan_instruction_fmt.contains("LENGKAP")
          || p.plan_instruction_fmt.contains("FULL name"),
        "plan must remind full-name mentions ({lang})"
      );
      assert!(
        p.moderator_prompt_fmt.contains("lengkap")
          || p.moderator_prompt_fmt.contains("full name"),
        "moderator must remind full-name tagging ({lang})"
      );
      assert!(
        p.review_plan_fmt.contains("lengkap")
          || p.review_plan_fmt.contains("full name"),
        "review feedback must remind full names ({lang})"
      );
      assert!(
        p.side_ctx_mode_relay_fmt.contains("lengkap")
          || p.side_ctx_mode_relay_fmt.contains("full name"),
        "relay mode description must remind full names ({lang})"
      );
      assert!(
        !p.review_forwarded_media_fmt.is_empty(),
        "forwarded-media note missing ({lang})"
      );
      assert!(
        !p.review_forwarded_link_fmt.is_empty(),
        "forwarded-link note missing ({lang})"
      );
      assert!(
        !p.review_forwarded_failed_fmt.is_empty(),
        "forwarded-failed note missing ({lang})"
      );
      assert!(
        p.review_forwarded_failed_fmt.contains("{0}"),
        "forwarded-failed note must take the file list ({lang})"
      );
    }
    assert!(ZH.relay_note_fmt.contains("alex.allen1991@haimail.top"));
    assert!(!ZH.relay_note_fmt.contains("@小明"));
    assert!(ZH.relay_note_fmt.contains("完整名字"));
    assert!(ZH.plan_instruction_fmt.contains("完整名字"));
    assert!(ZH.moderator_prompt_fmt.contains("完整名字"));
    assert!(ZH.review_plan_fmt.contains("完整名字"));
    assert!(ZH.side_ctx_mode_relay_fmt.contains("完整名字"));
    assert!(!ZH.review_forwarded_media_fmt.is_empty());
    assert!(!ZH.review_forwarded_link_fmt.is_empty());
    assert!(!ZH.review_forwarded_failed_fmt.is_empty());
    assert!(ZH.review_forwarded_failed_fmt.contains("{0}"));
  }
}
