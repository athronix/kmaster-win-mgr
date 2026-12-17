//! Contract tests (Phase 4 quality gates G1..G8 from
//! `docs/02-设计/INTERFACE-page-json-v1.md` §7).

use serde_json::json;
use wsys::page::model::{Item, Level, PageBuilder, PageKind, Section, Tier};
use wsys::page::store::{global, ApprovalState};

fn sample_page() -> wsys::page::model::Page {
    PageBuilder::new("cleanup", "cleanup_scan", PageKind::Scan, "深度清理")
        .action("cleanup_apply")
        .section(
            Section::new("system", "系统垃圾", Tier::Green)
                .item(
                    Item::new("rule:system.user-temp", "旧临时文件")
                        .bytes(1024 * 1024)
                        .files(10)
                        .action("cleanup_apply")
                        .meta("ruleId", json!("system.user-temp")),
                )
                .item(
                    Item::new("rule:system.locked", "被占用")
                        .bytes(2048)
                        .readonly("正在使用")
                        .action("cleanup_apply"),
                ),
        )
        .build()
        .expect("页面应可构建")
}

#[test]
fn g1_mcp_adapter_is_read_only() {
    let source = include_str!("../src/mcp.rs");
    for forbidden in ["actions::execute", "actions::runners", "execute_deep_cleanup", "delete_"] {
        assert!(
            !source.contains(forbidden),
            "MCP 适配器不得引用破坏性符号: {forbidden}"
        );
    }
}

#[test]
fn g3_dangling_action_reference_is_rejected() {
    let result = PageBuilder::new("cleanup", "t", PageKind::Scan, "t")
        .section(
            Section::new("s", "s", Tier::Green).item(Item::new("a", "a").action("action_that_does_not_exist")),
        )
        .build();
    assert!(result.is_err(), "未声明的动作引用必须被拒绝");
}

#[test]
fn g3_duplicate_item_ids_are_rejected() {
    let result = PageBuilder::new("cleanup", "t", PageKind::Scan, "t")
        .action("cleanup_apply")
        .section(
            Section::new("s", "s", Tier::Green)
                .item(Item::new("dup", "a").action("cleanup_apply"))
                .item(Item::new("dup", "b").action("cleanup_apply")),
        )
        .build();
    assert!(result.is_err(), "重复 item id 必须被拒绝");
}

#[test]
fn g4_every_catalog_action_is_complete() {
    for (id, def) in wsys::actions::catalog::all() {
        assert!(!def.label.is_empty(), "{id} 缺 label");
        assert!(!def.impact.is_empty(), "{id} 缺 impact");
        assert!(!def.steps.is_empty(), "{id} 缺 steps");
        assert_eq!(def.requires.dialog, def.level >= Level::L3, "{id} dialog 与级别不匹配");
    }
}

#[test]
fn g6_real_execution_requires_an_approval() {
    let page = sample_page();
    let outcome = wsys::actions::execute(wsys::actions::ExecuteParams {
        page: &page,
        action_id: "cleanup_apply",
        item_ids: &["rule:system.user-temp".to_string()],
        dry_run: false,
        approval_id: "ap_does_not_exist",
        job_id: None,
        progress: None,
    });
    assert!(outcome.is_err(), "真实执行无审批单必须拒绝");
}

#[test]
fn rehearsal_needs_no_approval_but_mutates_nothing() {
    // 演练是唯一允许 agent 自行触发的执行形态：无审批单、不落盘。
    // Core 需要应用路径；这一步也证明演练确实走到了 Core 而不是空转。
    wsys::paths::bootstrap_core().expect("core bootstrap");
    let page = sample_page();
    let outcome = wsys::actions::execute(wsys::actions::ExecuteParams {
        page: &page,
        action_id: "cleanup_apply",
        item_ids: &["rule:system.user-temp".to_string()],
        dry_run: true,
        approval_id: "",
        job_id: None,
        progress: None,
    })
    .expect("演练无需审批");
    assert!(outcome.dry_run);
    assert_eq!(outcome.released_bytes, 0, "演练不得释放任何字节");
    assert!(outcome.results.iter().all(|r| r.released_bytes.unwrap_or(0) == 0));
}

#[test]
fn approval_decision_from_a_non_page_caller_is_refused() {
    // API token 不是审批凭据：错误码与自助提示必须明确。
    let error = wsys::error::WsysError::human_confirmation_required("缺少页面会话");
    assert_eq!(error.code, wsys::error::ErrorCode::HumanConfirmationRequired);
    assert_eq!(error.to_json()["code"], json!("HUMAN_CONFIRMATION_REQUIRED"));
    assert!(error.how_to.as_deref().unwrap_or("").contains("pageUrl"));
    assert!(!error.caller_should.is_empty());
}

#[test]
fn approval_is_one_shot_and_binds_the_item_set() {
    let page = sample_page();
    let store = global();
    let approval = store
        .create_approval(&page, "cleanup_apply", vec!["rule:system.user-temp".to_string()])
        .expect("应可创建审批单");
    assert_eq!(approval.state, ApprovalState::Pending);

    // Not yet approved → cannot consume.
    assert!(store
        .consume_approval(&approval.id, &page.page_id, "cleanup_apply", &["rule:system.user-temp".to_string()])
        .is_err());

    store.decide(&approval.id, true, None).expect("应可批准");

    // Different item set → refused.
    assert!(store
        .consume_approval(&approval.id, &page.page_id, "cleanup_apply", &["rule:system.locked".to_string()])
        .is_err());

    // Correct set → consumed.
    let consumed = store
        .consume_approval(&approval.id, &page.page_id, "cleanup_apply", &["rule:system.user-temp".to_string()])
        .expect("首次消费应成功");
    assert_eq!(consumed.state, ApprovalState::Consumed);

    // Second use → refused (one-shot).
    assert!(store
        .consume_approval(&approval.id, &page.page_id, "cleanup_apply", &["rule:system.user-temp".to_string()])
        .is_err());
}

#[test]
fn rejected_approval_cannot_execute() {
    let page = sample_page();
    let store = global();
    let approval = store
        .create_approval(&page, "cleanup_apply", vec!["rule:system.user-temp".to_string()])
        .expect("应可创建审批单");
    store.decide(&approval.id, false, None).expect("应可拒绝");
    let error = store
        .consume_approval(&approval.id, &page.page_id, "cleanup_apply", &["rule:system.user-temp".to_string()])
        .expect_err("已拒绝的审批单不可执行");
    assert_eq!(error.code, wsys::error::ErrorCode::ApprovalRejected);
}

#[test]
fn locked_items_cannot_be_approved() {
    let page = sample_page();
    let error = global()
        .create_approval(&page, "cleanup_apply", vec!["rule:system.locked".to_string()])
        .expect_err("只读条目不得进入审批");
    assert_eq!(error.code, wsys::error::ErrorCode::InvalidInput);
}

#[test]
fn large_selection_escalates_to_l8() {
    let page = PageBuilder::new("cleanup", "t", PageKind::Scan, "t")
        .action("cleanup_apply")
        .section(
            Section::new("s", "s", Tier::Orange).item(
                Item::new("rule:big", "大缓存")
                    .bytes(500 * 1024 * 1024)
                    .files(10)
                    .action("cleanup_apply"),
            ),
        )
        .build()
        .unwrap();
    let approval = global()
        .create_approval(&page, "cleanup_apply", vec!["rule:big".to_string()])
        .expect("应可创建审批单");
    assert_eq!(approval.level, Level::L8, "≥200MiB 必须升档到 L8");
    assert!(approval.requires.double_confirm);
}

#[test]
fn tool_list_is_read_only_and_annotated() {
    let tools = wsys::domains::tool_list_json();
    let list = tools.as_array().expect("应为数组");
    assert!(!list.is_empty());
    for tool in list {
        assert_eq!(tool["annotations"]["readOnlyHint"], json!(true));
        assert_eq!(tool["annotations"]["destructiveHint"], json!(false));
        assert_eq!(tool["_meta"]["risk"], json!("L0"));
        assert_eq!(tool["_meta"]["producesPage"], json!(true));
        assert!(tool["name"].as_str().unwrap().contains('_'), "工具名应为 <域>_<动作>");
    }
}

#[test]
fn planned_tools_are_not_callable() {
    for (name, _) in wsys::domains::planned_tools() {
        assert!(
            wsys::domains::find(name).is_none(),
            "规划中的工具 {name} 不应出现在已实现清单里"
        );
    }
}

#[test]
fn dims_are_filled_for_every_item() {
    let page = sample_page();
    for item in page.items() {
        assert!(item.dims.risk.is_some(), "{} 缺少 risk 维度", item.id);
        assert!(item.dims.action.is_some(), "{} 缺少 action 维度", item.id);
    }
}
// ── 参考实现对齐（docs/02-设计/RESEARCH-winMgr-adoptions.md）─────────────────

#[test]
fn gate_blocks_destructive_tool_without_ui() {
    // 协议层闸门：破坏性工具在 dryRun=false 时必须被拒，并给出可执行的下一步。
    let spec = wsys::domains::ToolSpec {
        name: "cleanup_apply",
        domain: "cleanup",
        description: "test",
        input: || json!({ "type": "object", "properties": {} }),
        handler: |_args| Err(wsys::error::WsysError::internal("不应被调用")),
        destructive: true,
        page_tool: "cleanup_scan",
    };

    // dryRun=true（默认）放行 → 只是预览
    assert!(wsys::domains::gate(&spec, &json!({})).is_ok());
    assert!(wsys::domains::gate(&spec, &json!({ "dryRun": true })).is_ok());

    // dryRun=false 被闸门拦下
    let error = wsys::domains::gate(&spec, &json!({ "dryRun": false })).expect_err("必须拦截");
    assert_eq!(error.code, wsys::error::ErrorCode::NeedUiConfirm);
    assert!(error.how_to.as_deref().unwrap_or("").contains("cleanup_scan"));
    assert!(!error.caller_should.is_empty(), "必须告诉调用方不要重试");

    let payload = error.to_json();
    assert_eq!(payload["code"], json!("NEED_UI_CONFIRM"));
    assert_eq!(payload["blocked"], json!(true));
    assert!(payload["callerShould"].as_array().is_some_and(|list| !list.is_empty()));
}

#[test]
fn read_only_tools_are_never_gated() {
    for spec in wsys::domains::tools() {
        assert!(!spec.destructive, "{} 当前构建里应为只读", spec.name);
        assert!(wsys::domains::gate(spec, &json!({ "dryRun": false })).is_ok());
    }
}

#[test]
fn own_state_directory_is_protected_from_cleanup() {
    // 教训 故障 1：工具不能删掉自己的状态文件。
    let state_root = wsys::paths::state_root().expect("应有状态目录");
    let inside = state_root.join("approvals.json").display().to_string();
    assert!(wsys::paths::is_self_path(&inside), "状态目录内的文件必须受保护");
    assert!(wsys::paths::is_self_path(&state_root.display().to_string()));
    assert!(!wsys::paths::is_self_path(r"C:\Windows\Temp"));

    let roots = wsys::paths::protected_roots();
    assert!(!roots.is_empty());
    assert!(roots.iter().any(|root| root.eq_ignore_ascii_case(&state_root.display().to_string())));
}

#[test]
fn requires_table_matches_reference_product() {
    use wsys::page::model::Level;
    let l2 = wsys::actions::controls::requires_for(Level::L2, false, false);
    assert!(l2.dialog && l2.backup && !l2.double_confirm, "L2 = 备份后标记");

    let l6 = wsys::actions::controls::requires_for(Level::L6, false, false);
    assert!(l6.dialog && !l6.double_confirm && l6.backup, "L6 只需一次确认 + 备份");

    for level in [Level::L7, Level::L8, Level::L9, Level::L10] {
        let req = wsys::actions::controls::requires_for(level, false, false);
        assert!(req.double_confirm, "{level:?} 必须双重确认");
        assert!(req.backup, "{level:?} 必须备份");
    }
    assert_eq!(
        wsys::actions::controls::requires_for(Level::L9, false, false)
            .type_confirm
            .as_deref(),
        Some("确认")
    );
    assert_eq!(
        wsys::actions::controls::requires_for(Level::L10, false, false)
            .type_confirm
            .as_deref(),
        Some("删除")
    );
}

#[test]
fn risk_control_kinds_use_the_shared_vocabulary() {
    use wsys::page::model::Level;
    const KNOWN: [&str; 8] = [
        "readonly",
        "backup_required",
        "reversible",
        "irreversible_delete",
        "elevate",
        "approval_required",
        "double_confirm",
        "type_confirm",
    ];
    for level in [
        Level::L0, Level::L1, Level::L2, Level::L3, Level::L4,
        Level::L5, Level::L6, Level::L7, Level::L8, Level::L9, Level::L10,
    ] {
        let req = wsys::actions::controls::requires_for(level, false, true);
        for kind in &req.kinds {
            assert!(KNOWN.contains(&kind.as_str()), "{level:?} 出现未知风控类别 {kind}");
        }
        assert!(!req.kinds.is_empty(), "{level:?} 至少要有一类风控");
    }
}

#[test]
fn navigation_actions_never_enter_the_execution_channel() {
    // `inspect` 必须只存在于导航目录里；一旦它出现在执行目录，`/api/execute` 就能
    // 走到它上面，而它没有审批、没有 ticket、没有大小校验 —— 这正是最危险的错位。
    for action_id in wsys::page::nav::all() {
        assert!(
            wsys::actions::catalog::definition(action_id).is_none(),
            "{action_id} 不该出现在执行动作目录里"
        );
        assert!(
            wsys::page::nav::reject_on_execute_channel(action_id).is_err(),
            "{action_id} 走执行通道必须被拒绝"
        );
    }
    // 反向：普通执行动作不能被导航通道当成可下钻项。
    assert!(wsys::page::nav::reject_on_execute_channel("cleanup_apply").is_ok());
    assert!(!wsys::page::nav::is_nav("cleanup_apply"));
}

#[test]
fn inspect_target_comes_from_the_page_not_from_the_caller() {
    // 伪造请求不能指定目标：`inspect` 只接受 (pageId, itemId)，路径来自页面记录。
    // 这里验证解析层：条目自带路径 → 原样返回；只读条目 → 拒绝；无路径 → 拒绝。
    let page = wsys::page::nav::nav_probe_page();
    let item_id = page.sections[0].items[0].id.clone();
    let path = wsys::page::nav::inspect_target(&page, &item_id).expect("应解析出路径");
    assert_eq!(path, page.sections[0].items[0].path.clone().unwrap());

    assert!(
        wsys::page::nav::inspect_target(&page, "item:does-not-exist").is_err(),
        "不存在的条目必须拒绝"
    );
}

#[test]
fn inspect_refuses_readonly_items() {
    // 受保护/无法测量/本产品自身路径的条目不给下钻：对它们做分析没有意义，
    // 而且会让"只读"这个标记变得可绕过。
    let mut page = wsys::page::nav::nav_probe_page();
    let item_id = {
        let item = page.sections[0].items.first_mut().expect("探针条目");
        item.readonly_reason = Some("受保护".to_string());
        item.id.clone()
    };
    assert!(wsys::page::nav::inspect_target(&page, &item_id).is_err());
}

#[test]
fn inspect_refuses_items_without_a_path() {
    let mut page = wsys::page::nav::nav_probe_page();
    let item_id = {
        let item = page
            .sections
            .first_mut()
            .and_then(|section| section.items.first_mut())
            .expect("探针页面应有条目");
        item.path = None;
        item.meta.remove("path");
        item.id.clone()
    };
    assert!(
        wsys::page::nav::inspect(&page, &item_id).is_err(),
        "没有路径的条目不能下钻"
    );
}

#[test]
fn g2_locked_items_lose_every_destructive_action() {
    // 域里忘了 action_clear() 也不能让受保护条目带删除按钮：
    // build() 必须剥掉所有非只读动作，并把它变成不可勾选。
    use wsys::page::model::{Item, PageBuilder, PageKind, Section, Tier};

    let page = PageBuilder::new("probe", "g2_probe", PageKind::Scan, "G2 探针")
        .action("cleanup_apply")
        .action("reveal_path")
        .section(
            Section::new("s", "s", Tier::Blue).item(
                Item::new("item:locked", "受保护目录")
                    .path("C:\\Windows".to_string())
                    .action("cleanup_apply")
                    .action("reveal_path")
                    .readonly("属于本产品自身数据"),
            ),
        )
        .build()
        .expect("页面应构建成功");

    let item = &page.sections[0].items[0];
    assert!(
        !item.actions.iter().any(|a| a == "cleanup_apply"),
        "只读条目不该保留破坏性动作，实际：{:?}",
        item.actions
    );
    assert!(item.actions.iter().any(|a| a == "reveal_path"), "只读动作应保留");
    assert!(!item.selectable, "只读条目必须不可勾选");
}

#[test]
fn g2_blocked_items_without_readonly_reason_are_also_locked() {
    // `meta.blockReason` 是第二条锁定信号（域里用 meta 标记"为什么不能动"）。
    use serde_json::json;
    use wsys::page::model::{Item, PageBuilder, PageKind, Section, Tier};

    let page = PageBuilder::new("probe", "g2_probe2", PageKind::Scan, "G2 探针2")
        .action("cleanup_apply")
        .section(
            Section::new("s", "s", Tier::Blue).item(
                Item::new("item:blocked", "被标记的条目")
                    .action("cleanup_apply")
                    .meta("blockReason", json!("selfProtected")),
            ),
        )
        .build()
        .expect("页面应构建成功");

    let item = &page.sections[0].items[0];
    assert!(
        !item.actions.iter().any(|a| a == "cleanup_apply"),
        "带 blockReason 的条目不该保留破坏性动作，实际：{:?}",
        item.actions
    );
    assert!(!item.selectable);
}

#[test]
fn g2_items_with_a_path_keep_path_and_do_not_auto_inject_reveal() {
    // 「定位」已并入「查看」：渲染层（report.html）对有 path 的条目自动给出「查看」
    // 入口，模型层不再向每个条目自动塞 reveal_path（那条会变成噪音按钮）。
    use wsys::page::model::{Item, PageBuilder, PageKind, Section, Tier};

    let page = PageBuilder::new("probe", "g2_probe3", PageKind::Scan, "G2 探针3")
        .action("reveal_path")
        .section(
            Section::new("s", "s", Tier::Blue).item(
                Item::new("item:path", "有路径的条目").path("C:\\Windows\\Temp".to_string()),
            ),
        )
        .build()
        .expect("页面应构建成功");

    let item = &page.sections[0].items[0];
    assert_eq!(item.path.as_deref(), Some("C:\\Windows\\Temp"));
    assert!(
        !item.actions.iter().any(|a| a == "reveal_path"),
        "渲染层负责「查看」，模型层不应自动注入 reveal_path，实际：{:?}",
        item.actions
    );
}

#[test]
fn g3_page_view_required_is_a_stable_distinct_code() {
    // 客户端要能靠 code 判断"该去打开页面"，不能只靠文案。
    // 它与 HUMAN_CONFIRMATION_REQUIRED 必须区分：前者是"先打开页面"，
    // 后者是"这一步必须由人在页面上做决策"。
    let view = wsys::error::WsysError::page_view_required("pg_x");
    assert_eq!(view.code.as_str(), "PAGE_VIEW_REQUIRED");
    assert!(view.how_to.as_deref().unwrap_or_default().contains("/view/pg_x"));

    let decision = wsys::error::WsysError::human_confirmation_required("决定审批");
    assert_eq!(decision.code.as_str(), "HUMAN_CONFIRMATION_REQUIRED");
    assert_ne!(view.code.as_str(), decision.code.as_str());
}

#[test]
fn g3_rehearsal_never_needs_an_approval_or_a_page_view() {
    // 演练是 MCP/CLI 唯一能触发的执行形态，它必须同时满足：
    // 不需要审批、不产生副作用。页面会话闸只加在真实执行上，
    // 所以演练路径根本不该出现 PAGE_VIEW_REQUIRED。
    use wsys::page::model::{Item, PageBuilder, PageKind, Section, Tier};

    let page = PageBuilder::new("probe", "g3_probe", PageKind::Scan, "G3 探针")
        .action("cleanup_apply")
        .section(
            Section::new("s", "s", Tier::Orange)
                .item(Item::new("item:1", "可清理项").action("cleanup_apply")),
        )
        .build()
        .expect("页面应构建成功");

    let outcome = wsys::actions::execute(wsys::actions::ExecuteParams {
        page: &page,
        action_id: "cleanup_apply",
        item_ids: &["item:1".to_string()],
        dry_run: true,
        approval_id: "",
        job_id: None,
        progress: None,
    });
    // 演练允许成功（或因为真实环境不可写而报别的错），但绝不能报审批/页面会话类错误。
    if let Err(error) = outcome {
        let code = error.code.as_str();
        assert_ne!(code, "APPROVAL_REQUIRED");
        assert_ne!(code, "PAGE_VIEW_REQUIRED");
    }
}
