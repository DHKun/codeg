# PARITY 附录：界面用到的后端接口

本文件由 `docs/native/tools/api_map.py` 生成，不要手改。合并上游后重新运行脚本即可更新。

## 总览

| 项目 | 数量 |
|---|---|
| `api.ts` 导出函数 | 468 |
| 其中直接调用后端命令的 | 454 |
| 被 `api.ts` 调用到的不同命令 | 452 |
| Rust 侧 Tauri 命令总数 | 592 |
| 其中不依赖 Tauri 的（`cfg_attr`） | 455 |
| 其中仅桌面的（`#[tauri::command]`） | 137 |
| `_core` 函数 | 353 |
| Axum 路由（`web/router.rs`） | 522 |

`api.ts` 调用到的命令，按原生端的可达方式分：

| 可达方式 | 命令数 |
|---|---|
| `core` | 230 |
| `direct` | 200 |
| `web handler` | 15 |
| `desktop shell` | 5 |
| `route only` | 2 |

| 标记 | 含义 |
|---|---|
| `core` | 有同名的 `_core` 函数，原生端直接调用它 |
| `direct` | 命令函数本身不依赖 Tauri（`cfg_attr` 标注），原生端可直接调用 |
| `web handler` | 只有 `#[tauri::command]` 版本和一条 Axum 路由，逻辑在 web handler 里，需要逐个看怎么复用 |
| `desktop shell` | 只有 `#[tauri::command]` 版本，没有 `_core` 也没有路由：窗口、对话框这类桌面壳职责，原生端要自己实现 |
| `route only` | 没有 Tauri 命令，只有路由（web 模式专用） |
| `MISSING` | 在 Rust 侧没找到同名命令，需要人工确认 |

## 按 `api.ts` 的分节

### (file head)

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `listConversations` | `list_conversations` | `direct` | `commands/conversations.rs` | lib |
| `getConversation` | `get_conversation` | `direct` | `commands/conversations.rs` | components/message, lib |
| `listFolders` | `list_folders` | `direct` | `commands/conversations.rs` | components/settings, lib |
| `getStats` | `get_stats` | `direct` | `commands/conversations.rs` | lib |
| `getSidebarData` | `get_sidebar_data` | `direct` | `commands/conversations.rs` | lib |

### ACP commands

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `acpConnect` | `acp_connect` | `direct` | `commands/acp.rs` | contexts, lib |
| `stripUploadedImagePayloads` | — | — | — | components/chat |
| `acpPrompt` | `acp_prompt` | `direct` | `commands/acp.rs` | contexts, lib |
| `acpSetMode` | `acp_set_mode` | `direct` | `commands/acp.rs` | contexts, lib |
| `acpSetConfigOption` | `acp_set_config_option` | `direct` | `commands/acp.rs` | components/settings, contexts, lib |
| `acpGoalControl` | `acp_goal_control` | `direct` | `commands/acp.rs` | contexts |
| `acpCancel` | `acp_cancel` | `direct` | `commands/acp.rs` | contexts, lib |
| `acpFork` | `acp_fork` | `direct` | `commands/acp.rs` | components/conversations, lib |
| `acpStopAsyncTask` | `acp_stop_async_task` | `direct` | `commands/acp.rs` | components/canvas, components/conversations |
| `acpRespondPermission` | `acp_respond_permission` | `direct` | `commands/acp.rs` | app/pet-panel, contexts, lib |
| `acpAnswerQuestion` | `acp_answer_question` | `direct` | `commands/acp.rs` | contexts |
| `acpAnswerPlanApproval` | `acp_answer_plan_approval` | `direct` | `commands/acp.rs` | contexts |
| `acpDisconnect` | `acp_disconnect` | `direct` | `commands/acp.rs` | contexts, hooks, lib, stores |
| `acpTouchConnection` | `acp_touch_connection` | `direct` | `commands/acp.rs` | contexts |
| `acpListConnections` | `acp_list_connections` | `direct` | `commands/acp.rs` | lib |
| `acpGetSessionSnapshot` | `acp_get_session_snapshot` | `core` | `commands/acp.rs` | contexts, hooks |
| `acpGetSessionSnapshotByConversation` | `acp_get_session_snapshot_by_conversation` | `core` | `commands/acp.rs` | — |
| `acpFindConnectionForConversation` | `acp_find_connection_for_conversation` | `core` | `commands/acp.rs` | contexts |
| `acpListAgents` | `acp_list_agents` | `core` | `commands/acp.rs` | components/conversations, components/settings, hooks, lib, stores |
| `acpGetAgentStatus` | `acp_get_agent_status` | `core` | `commands/acp.rs` | components/settings, contexts, lib |
| `acpEnvDiagnostics` | `acp_env_diagnostics` | `core` | `commands/acp.rs` | components/settings |
| `acpClearBinaryCache` | `acp_clear_binary_cache` | `direct` | `commands/acp.rs` | components/settings, lib |
| `acpScanLeakedTemp` | `acp_scan_leaked_temp` | `direct` | `commands/acp.rs` | components/settings |
| `acpReclaimLeakedTemp` | `acp_reclaim_leaked_temp` | `direct` | `commands/acp.rs` | components/settings |
| `acpDownloadAgentBinary` | `acp_download_agent_binary` | `core` | `commands/acp.rs` | components/settings, lib |
| `acpInstallUvTool` | `acp_install_uv_tool` | `core` | `commands/acp.rs` | components/settings, lib |
| `acpDetectAgentLocalVersion` | `acp_detect_agent_local_version` | `core` | `commands/acp.rs` | components/settings, lib |
| `acpFetchAgentLatestRelease` | `acp_fetch_agent_latest_release` | `core` | `commands/acp.rs` | components/settings |
| `acpPrepareNpxAgent` | `acp_prepare_npx_agent` | `core` | `commands/acp.rs` | components/settings, lib |
| `acpUninstallAgent` | `acp_uninstall_agent` | `core` | `commands/acp.rs` | components/settings, lib |
| `acpUpdateAgentPreferences` | `acp_update_agent_preferences` | `core` | `commands/acp.rs` | lib |
| `acpUpdateAgentEnv` | `acp_update_agent_env` | `core` | `commands/acp.rs` | components/settings |
| `acpUpdateAgentConfig` | `acp_update_agent_config` | `core` | `commands/acp.rs` | components/settings |
| `acpQoderAuthStatus` | `acp_qoder_auth_status` | `core` | `commands/acp.rs` | components/settings |
| `acpCursorAuthStatus` | `acp_cursor_auth_status` | `core` | `commands/acp.rs` | components/settings |
| `acpCursorListModels` | `acp_cursor_list_models` | `core` | `commands/acp.rs` | components/settings |
| `acpUpdateHermesConfig` | `acp_update_hermes_config` | `core` | `commands/acp.rs` | components/settings |
| `acpUpdateKimiCodeConfig` | `acp_update_kimi_code_config` | `core` | `commands/acp.rs` | components/settings |
| `acpFetchKimiModels` | `acp_fetch_kimi_models` | `core` | `commands/acp.rs` | components/settings |
| `acpUpdatePiConfig` | `acp_update_pi_config` | `core` | `commands/acp.rs` | components/settings |
| `loadPiConfig` | `acp_load_pi_config` | `direct` | `commands/acp.rs` | components/settings |
| `listPiModelCapabilities` | `acp_list_pi_model_capabilities` | `direct` | `commands/acp.rs` | components/settings |
| `loadDeepSeekModelCatalog` | `acp_load_deepseek_model_catalog` | `direct` | `commands/deepseek_settings.rs` | components/settings |
| `updateDeepSeekModelCatalog` | `acp_update_deepseek_model_catalog` | `direct` | `commands/deepseek_settings.rs` | components/settings |
| `acpValidatePiCommand` | `acp_validate_pi_command` | `core` | `commands/acp.rs` | components/settings |
| `acpSyncAntigravitySettings` | `acp_sync_antigravity_settings` | `core` | `commands/acp.rs` | components/settings |
| `acpAntigravityLoginStart` | `acp_antigravity_login_start` | `core` | `commands/acp.rs` | components/settings |
| `acpAntigravityLoginFinish` | `acp_antigravity_login_finish` | `core` | `commands/acp.rs` | components/settings |
| `acpAntigravityLoginCancel` | `acp_antigravity_login_cancel` | `core` | `commands/acp.rs` | components/settings |
| `acpAntigravitySignOut` | `acp_antigravity_sign_out` | `core` | `commands/acp.rs` | components/settings |
| `acpPiProjectTrustState` | `acp_pi_project_trust_state` | `core` | `commands/acp.rs` | components/chat |
| `acpPiSetProjectTrust` | `acp_pi_set_project_trust` | `core` | `commands/acp.rs` | components/chat, components/settings |
| `acpPiAcknowledgeProjectTrust` | `acp_pi_acknowledge_project_trust` | `core` | `commands/acp.rs` | components/chat |
| `acpPiListTrustEntries` | `acp_pi_list_trust_entries` | `core` | `commands/acp.rs` | components/settings |
| `acpInstallPiBinary` | `acp_install_pi_binary` | `core` | `commands/acp.rs` | components/settings |
| `acpUninstallPiBinary` | `acp_uninstall_pi_binary` | `core` | `commands/acp.rs` | components/settings |
| `acpOpenHermesSetupTerminal` | `acp_open_hermes_setup_terminal` | `direct` | `commands/acp.rs` | components/settings |
| `acpRevealHermesHome` | `acp_reveal_hermes_home` | `direct` | `commands/acp.rs` | components/settings |
| `acpReorderAgents` | `acp_reorder_agents` | `core` | `commands/acp.rs` | components/settings, lib |
| `acpListCustomAgents` | `acp_list_custom_agents` | `core` | `commands/custom_agents.rs` | components/settings |
| `acpSaveCustomAgent` | `acp_save_custom_agent` | `core` | `commands/custom_agents.rs` | components/settings |
| `acpPatchCustomAgent` | — | — | — | components/settings |
| `acpDeleteCustomAgent` | `acp_delete_custom_agent` | `core` | `commands/custom_agents.rs` | components/settings |
| `acpFetchRegistryCatalog` | `acp_fetch_registry_catalog` | `core` | `commands/custom_agents.rs` | components/settings |
| `acpAddRegistryAgent` | `acp_add_registry_agent` | `core` | `commands/custom_agents.rs` | components/settings |
| `acpCurrentPlatform` | `acp_current_platform` | `core` | `commands/custom_agents.rs` | components/settings |
| `codexRequestDeviceCode` | `codex_request_device_code` | `core` | `commands/acp.rs` | components/settings |
| `codexPollDeviceCode` | `codex_poll_device_code` | `core` | `commands/acp.rs` | components/settings |
| `acpPreflight` | `acp_preflight` | `direct` | `commands/acp.rs` | components/settings, lib |
| `opencodeListPlugins` | `opencode_list_plugins` | `core` | `commands/acp.rs` | components/settings |
| `opencodeProviderCatalog` | `opencode_provider_catalog` | `core` | `commands/acp.rs` | components/settings |
| `codexBundledCatalog` | `codex_bundled_catalog` | `core` | `commands/acp.rs` | components/settings |
| `opencodeInstallPlugins` | `opencode_install_plugins` | `core` | `commands/acp.rs` | components/settings |
| `opencodeUninstallPlugin` | `opencode_uninstall_plugin` | `core` | `commands/acp.rs` | components/settings |
| `acpListAgentSkills` | `acp_list_agent_skills` | `direct` | `commands/acp.rs` | components/settings, hooks, lib |
| `acpReadAgentSkill` | `acp_read_agent_skill` | `direct` | `commands/acp.rs` | components/settings, lib |
| `acpSaveAgentSkill` | `acp_save_agent_skill` | `direct` | `commands/acp.rs` | components/settings, lib |
| `acpDeleteAgentSkill` | `acp_delete_agent_skill` | `direct` | `commands/acp.rs` | components/settings, lib |

### Experts (built-in expert skills)

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `expertsList` | `experts_list` | `direct` | `commands/experts.rs` | components/settings, hooks |
| `expertsGetInstallStatus` | `experts_get_install_status` | `direct` | `commands/experts.rs` | — |
| `expertsListAllInstallStatuses` | `experts_list_all_install_statuses` | `direct` | `commands/experts.rs` | components/settings, hooks |
| `expertsApplyLinks` | `experts_apply_links` | `direct` | `commands/experts.rs` | components/settings |
| `expertsLinkToAgent` | `experts_link_to_agent` | `direct` | `commands/experts.rs` | — |
| `expertsUnlinkFromAgent` | `experts_unlink_from_agent` | `direct` | `commands/experts.rs` | — |
| `expertsReadContent` | `experts_read_content` | `direct` | `commands/experts.rs` | components/settings |
| `expertsOpenCentralDir` | `experts_open_central_dir` | `direct` | `commands/experts.rs` | components/settings |

### Science (built-in scientific-research skills)

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `scienceList` | `science_list` | `direct` | `commands/science.rs` | components/settings, hooks |
| `scienceGetInstallStatus` | `science_get_install_status` | `direct` | `commands/science.rs` | — |
| `scienceListAllInstallStatuses` | `science_list_all_install_statuses` | `direct` | `commands/science.rs` | components/settings, hooks |
| `scienceApplyLinks` | `science_apply_links` | `direct` | `commands/science.rs` | components/settings |
| `scienceLinkToAgent` | `science_link_to_agent` | `direct` | `commands/science.rs` | — |
| `scienceUnlinkFromAgent` | `science_unlink_from_agent` | `direct` | `commands/science.rs` | — |
| `scienceReadContent` | `science_read_content` | `direct` | `commands/science.rs` | components/settings |
| `scienceOpenCentralDir` | `science_open_central_dir` | `direct` | `commands/science.rs` | — |

### Custom (user-authored) skills

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `customList` | `custom_list` | `direct` | `commands/custom_skills.rs` | components/settings |
| `customListAllInstallStatuses` | `custom_list_all_install_statuses` | `direct` | `commands/custom_skills.rs` | components/settings |
| `customApplyLinks` | `custom_apply_links` | `direct` | `commands/custom_skills.rs` | components/settings |
| `customReadSkill` | `custom_read_skill` | `direct` | `commands/custom_skills.rs` | components/settings |
| `customCreateSkill` | `custom_create_skill` | `direct` | `commands/custom_skills.rs` | components/settings |
| `customSaveSkill` | `custom_save_skill` | `direct` | `commands/custom_skills.rs` | components/settings |
| `customDuplicateSkill` | `custom_duplicate_skill` | `direct` | `commands/custom_skills.rs` | components/settings |
| `customImportSkill` | `custom_import_skill` | `direct` | `commands/custom_skills.rs` | components/settings |
| `customImportFromAgent` | `custom_import_from_agent` | `direct` | `commands/custom_skills.rs` | components/settings |
| `customDeleteSkills` | `custom_delete_skills` | `direct` | `commands/custom_skills.rs` | components/settings |

### Office tools

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `officecliDetect` | `officecli_detect` | `direct` | `commands/office_tools.rs` | components/settings |
| `officecliInstall` | `officecli_install` | `core` | `commands/office_tools.rs` | components/settings |
| `officecliUninstall` | `officecli_uninstall` | `direct` | `commands/office_tools.rs` | components/settings |
| `officecliListSkills` | `officecli_list_skills` | `direct` | `commands/office_tools.rs` | components/settings |
| `officecliSyncSkills` | `officecli_sync_skills` | `direct` | `commands/office_tools.rs` | components/settings |
| `officecliSkillLinkToAgent` | `officecli_skill_link_to_agent` | `direct` | `commands/office_tools.rs` | — |
| `officecliSkillUnlinkFromAgent` | `officecli_skill_unlink_from_agent` | `direct` | `commands/office_tools.rs` | — |
| `officecliSkillGetInstallStatus` | `officecli_skill_get_install_status` | `direct` | `commands/office_tools.rs` | — |
| `officecliSkillListAllInstallStatuses` | `officecli_skill_list_all_install_statuses` | `direct` | `commands/office_tools.rs` | components/settings, hooks |
| `officecliSkillApplyLinks` | `officecli_skill_apply_links` | `direct` | `commands/office_tools.rs` | components/settings |
| `officecliSkillReadContent` | `officecli_skill_read_content` | `direct` | `commands/office_tools.rs` | components/settings |
| `officecliRenderHtml` | `officecli_render_html` | `direct` | `commands/office_tools.rs` | — |
| `startOfficeWatch` | `start_office_watch` | `core` | `commands/office_tools.rs` | components/files |
| `stopOfficeWatch` | `stop_office_watch` | `core` | `commands/office_tools.rs` | components/files |
| `getSystemProxySettings` | `get_system_proxy_settings` | `direct` | `commands/system_settings.rs` | components/settings, lib |
| `updateSystemProxySettings` | `update_system_proxy_settings` | `direct` | `commands/system_settings.rs` | components/settings, lib |
| `getSystemLanguageSettings` | `get_system_language_settings` | `direct` | `commands/system_settings.rs` | components, lib |
| `updateSystemLanguageSettings` | `update_system_language_settings` | `direct` | `commands/system_settings.rs` | components/settings, lib |
| `getSystemTerminalSettings` | `get_system_terminal_settings` | `direct` | `commands/system_settings.rs` | components/settings, contexts, lib |
| `updateSystemTerminalSettings` | `update_system_terminal_settings` | `direct` | `commands/system_settings.rs` | components/settings, lib |
| `getAvailableTerminalShells` | `get_available_terminal_shells` | `direct` | `commands/system_settings.rs` | components/settings, lib |
| `probeTerminalShellPath` | `probe_terminal_shell_path` | `core` | `commands/system_settings.rs` | components/settings, lib |
| `getSystemRenderingSettings` | `get_system_rendering_settings` | `direct` | `commands/system_settings.rs` | components/settings, lib |
| `updateSystemRenderingSettings` | `update_system_rendering_settings` | `direct` | `commands/system_settings.rs` | components/settings, lib |
| `getSystemAutostartSettings` | `get_system_autostart_settings` | `direct` | `commands/system_settings.rs` | components/settings, lib |
| `updateSystemAutostartSettings` | `update_system_autostart_settings` | `direct` | `commands/system_settings.rs` | components/settings, lib |

### Close window behavior

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `getSystemCloseBehaviorSettings` | `get_system_close_behavior_settings` | `direct` | `commands/system_settings.rs` | components/settings |
| `updateSystemCloseBehaviorSettings` | `update_system_close_behavior_settings` | `direct` | `commands/system_settings.rs` | components/settings |
| `resolveCloseRequest` | `resolve_close_request` | `direct` | `commands/system_settings.rs` | components/workspace |
| `listenCloseRequest` | — | — | — | components/workspace |

### Logging

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `getLogSettings` | `get_log_settings` | `core` | `commands/logging.rs` | components/settings |
| `setLogSettings` | `set_log_settings` | `core` | `commands/logging.rs` | components/settings |
| `getRecentLogs` | `get_recent_logs` | `core` | `commands/logging.rs` | components/settings |
| `listLogFiles` | `list_log_files` | `core` | `commands/logging.rs` | components/settings |
| `openLogsDir` | `open_logs_dir` | `core` | `commands/logging.rs` | components/settings |
| `readLogFile` | `read_log_file` | `route only` | — | components/settings |
| `subscribeLogAppended` | — | — | — | components/settings |
| `subscribeLogSettingsChanged` | — | — | — | components/settings |

### Version Control

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `detectGit` | `detect_git` | `core` | `commands/version_control.rs` | components/settings, lib |
| `testGitPath` | `test_git_path` | `direct` | `commands/version_control.rs` | components/settings, lib |
| `getGitSettings` | `get_git_settings` | `direct` | `commands/version_control.rs` | components/settings, lib |
| `updateGitSettings` | `update_git_settings` | `direct` | `commands/version_control.rs` | components/settings, lib |
| `getGitHubAccounts` | `get_github_accounts` | `direct` | `commands/version_control.rs` | components/settings, contexts, lib |
| `validateGitHubToken` | `validate_github_token` | `direct` | `commands/version_control.rs` | components/settings, contexts, lib |
| `validateGitLabToken` | `validate_gitlab_token` | `direct` | `commands/version_control.rs` | components/settings |
| `validateGiteaToken` | `validate_gitea_token` | `direct` | `commands/version_control.rs` | components/settings |
| `updateGitHubAccounts` | `update_github_accounts` | `direct` | `commands/version_control.rs` | components/settings, contexts, lib |
| `saveAccountToken` | `save_account_token` | `direct` | `commands/version_control.rs` | components/settings, contexts, lib |
| `getAccountToken` | `get_account_token` | `direct` | `commands/version_control.rs` | components/settings, lib |
| `deleteAccountToken` | `delete_account_token` | `direct` | `commands/version_control.rs` | components/settings, lib |
| `mcpScanLocal` | `mcp_scan_local` | `direct` | `commands/mcp.rs` | components/settings, lib |
| `mcpListMarketplaces` | `mcp_list_marketplaces` | `direct` | `commands/mcp.rs` | components/settings, lib |
| `mcpSearchMarketplace` | `mcp_search_marketplace` | `direct` | `commands/mcp.rs` | components/settings, lib |
| `mcpGetMarketplaceServerDetail` | `mcp_get_marketplace_server_detail` | `direct` | `commands/mcp.rs` | components/settings, lib |
| `mcpInstallFromMarketplace` | `mcp_install_from_marketplace` | `direct` | `commands/mcp.rs` | components/settings, lib |
| `mcpUpsertLocalServer` | `mcp_upsert_local_server` | `direct` | `commands/mcp.rs` | components/settings, lib |
| `mcpSetServerApps` | `mcp_set_server_apps` | `direct` | `commands/mcp.rs` | lib |
| `mcpRemoveServer` | `mcp_remove_server` | `direct` | `commands/mcp.rs` | components/settings, lib |

### Folder history commands

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `loadFolderHistory` | `load_folder_history` | `core` | `commands/folders.rs` | components/settings, lib |
| `getFolder` | `get_folder` | `core` | `commands/folders.rs` | app/commit, app/merge, app/push, app/stash, components/layout, contexts, lib, stores |
| `listAllConversations` | `list_all_conversations` | `core` | `commands/conversations.rs` | components/chat, components/conversations, lib, stores |
| `listChildConversations` | `list_child_conversations` | `core` | `commands/conversations.rs` | components/conversations, lib |
| `listOpenedTabs` | `list_opened_tabs` | `core` | `commands/conversations.rs` | lib, stores |
| `saveOpenedTabs` | `save_opened_tabs` | `core` | `commands/conversations.rs` | lib, stores |
| `listOpenFolderDetails` | `list_open_folder_details` | `core` | `commands/folders.rs` | lib, stores |
| `listAllFolderDetails` | `list_all_folder_details` | `core` | `commands/folders.rs` | stores |
| `openFolderById` | `open_folder_by_id` | `core` | `commands/folders.rs` | lib, stores |
| `removeFolderFromWorkspace` | `remove_folder_from_workspace` | `core` | `commands/folders.rs` | components/conversations, lib, stores |
| `listFolderGroups` | `list_folder_groups` | `core` | `commands/folders.rs` | lib, stores |
| `createFolderGroup` | `create_folder_group` | `core` | `commands/folders.rs` | components/conversations, lib, stores |
| `updateFolderGroup` | `update_folder_group` | `core` | `commands/folders.rs` | components/conversations, lib, stores |
| `deleteFolderGroup` | `delete_folder_group` | `core` | `commands/folders.rs` | components/conversations, lib, stores |
| `applySidebarLayout` | `apply_sidebar_layout` | `core` | `commands/folders.rs` | components/conversations, lib, stores |
| `setFolderGroup` | `set_folder_group` | `core` | `commands/folders.rs` | components/conversations, lib, stores |
| `listConversationTags` | `list_conversation_tags` | `core` | `commands/conversation_tags.rs` | stores |
| `createConversationTag` | `create_conversation_tag` | `core` | `commands/conversation_tags.rs` | stores |
| `updateConversationTag` | `update_conversation_tag` | `core` | `commands/conversation_tags.rs` | stores |
| `deleteConversationTag` | `delete_conversation_tag` | `core` | `commands/conversation_tags.rs` | stores |
| `reorderConversationTags` | `reorder_conversation_tags` | `core` | `commands/conversation_tags.rs` | stores |
| `getConversationBranchTag` | `get_conversation_branch_tag` | `core` | `commands/conversation_tags.rs` | stores |
| `updateConversationBranchTag` | `update_conversation_branch_tag` | `core` | `commands/conversation_tags.rs` | stores |
| `updateConversationTags` | `update_conversation_tags` | `core` | `commands/conversation_tags.rs` | lib |
| `updateFolderColor` | `update_folder_color` | `core` | `commands/folders.rs` | components/conversations |
| `updateFolderAlias` | `update_folder_alias` | `core` | `commands/folders.rs` | components/conversations |
| `updateFolderDefaultAgent` | `update_folder_default_agent` | `core` | `commands/folders.rs` | components/conversations |
| `importLocalConversations` | `import_local_conversations` | `core` | `commands/conversations.rs` | lib |
| `scanImportableSessions` | `scan_importable_sessions` | `core` | `commands/conversations.rs` | components/import-sessions |
| `importSelectedSessions` | `import_selected_sessions` | `core` | `commands/conversations.rs` | components/import-sessions |
| `getFolderConversation` | `get_folder_conversation` | `core` | `commands/conversations.rs` | components/conversations, components/tasks, hooks, lib, stores |
| `getFolderConversationTurns` | `get_folder_conversation_turns` | `core` | `commands/conversations.rs` | stores |
| `removeFolderFromHistory` | `remove_folder_from_history` | `core` | `commands/folders.rs` | lib |
| `createFolderDirectory` | `create_folder_directory` | `direct` | `commands/folders.rs` | lib |
| `cloneRepository` | `clone_repository` | `core` | `commands/folders.rs` | components/conversations, components/layout, lib |
| `getGitBranch` | `get_git_branch` | `direct` | `commands/folders.rs` | components/layout, components/shared, lib |
| `getGitHead` | `get_git_head` | `direct` | `commands/folders.rs` | contexts, lib, stores |
| `gitInit` | `git_init` | `direct` | `commands/folders.rs` | components/layout, lib |
| `gitPull` | `git_pull` | `core` | `commands/folders.rs` | hooks, lib |
| `gitStartPullMerge` | `git_start_pull_merge` | `direct` | `commands/folders.rs` | components/merge, lib |
| `gitHasMergeHead` | `git_has_merge_head` | `direct` | `commands/folders.rs` | lib |
| `gitFetch` | `git_fetch` | `core` | `commands/folders.rs` | hooks, lib |
| `gitUpdateBranch` | `git_update_branch` | `core` | `commands/folders.rs` | hooks |
| `gitPushInfo` | `git_push_info` | `direct` | `commands/folders.rs` | components/layout, lib |
| `gitPush` | `git_push` | `core` | `commands/folders.rs` | components/layout, lib |
| `gitNewBranch` | `git_new_branch` | `direct` | `commands/folders.rs` | components/layout, lib |
| `gitWorktreeAdd` | `git_worktree_add` | `direct` | `commands/folders.rs` | components/layout, lib |
| `gitCheckout` | `git_checkout` | `direct` | `commands/folders.rs` | hooks, lib |
| `gitListBranches` | `git_list_branches` | `direct` | `commands/folders.rs` | lib |
| `gitListAllBranches` | `git_list_all_branches` | `direct` | `commands/folders.rs` | components/layout, components/shared, lib |
| `gitMerge` | `git_merge` | `direct` | `commands/folders.rs` | components/layout, lib |
| `gitRebase` | `git_rebase` | `direct` | `commands/folders.rs` | components/layout, lib |
| `gitDeleteBranch` | `git_delete_branch` | `direct` | `commands/folders.rs` | components/layout |
| `gitRemoveWorktree` | `git_remove_worktree` | `core` | `commands/folders.rs` | components/layout |
| `gitDeleteRemoteBranch` | `git_delete_remote_branch` | `core` | `commands/folders.rs` | components/layout |
| `gitListConflicts` | `git_list_conflicts` | `direct` | `commands/folders.rs` | components/layout, components/merge, lib |
| `gitConflictFileVersions` | `git_conflict_file_versions` | `direct` | `commands/folders.rs` | components/merge, lib |
| `gitResolveConflict` | `git_resolve_conflict` | `direct` | `commands/folders.rs` | components/merge, lib |
| `gitAbortOperation` | `git_abort_operation` | `direct` | `commands/folders.rs` | components/layout, components/merge, lib |
| `gitContinueOperation` | `git_continue_operation` | `direct` | `commands/folders.rs` | components/layout, components/merge, lib |
| `openMergeWindow` | `open_merge_window` | `direct` | `commands/windows.rs` | components/layout, lib |
| `openStashWindow` | `open_stash_window` | `direct` | `commands/windows.rs` | hooks, lib |
| `openPushWindow` | `open_push_window` | `direct` | `commands/windows.rs` | components/layout, hooks, lib |
| `gitStashPush` | `git_stash_push` | `direct` | `commands/folders.rs` | components/layout, lib |
| `gitStashPop` | `git_stash_pop` | `direct` | `commands/folders.rs` | lib |
| `gitStashList` | `git_stash_list` | `direct` | `commands/folders.rs` | components/layout, lib |
| `gitStashApply` | `git_stash_apply` | `direct` | `commands/folders.rs` | components/layout, lib |
| `gitStashDrop` | `git_stash_drop` | `direct` | `commands/folders.rs` | components/layout, lib |
| `gitStashClear` | `git_stash_clear` | `direct` | `commands/folders.rs` | lib |
| `gitStashShow` | `git_stash_show` | `direct` | `commands/folders.rs` | components/layout, lib |
| `gitListRemotes` | `git_list_remotes` | `direct` | `commands/folders.rs` | components/layout, contexts, lib |
| `gitFetchRemote` | `git_fetch_remote` | `core` | `commands/folders.rs` | components/layout, lib |
| `gitAddRemote` | `git_add_remote` | `direct` | `commands/folders.rs` | components/layout, lib |
| `gitRemoveRemote` | `git_remove_remote` | `direct` | `commands/folders.rs` | components/layout, lib |
| `gitSetRemoteUrl` | `git_set_remote_url` | `direct` | `commands/folders.rs` | components/layout, lib |
| `gitStatus` | `git_status` | `direct` | `commands/folders.rs` | components/layout, lib |
| `gitDiff` | `git_diff` | `direct` | `commands/folders.rs` | contexts, lib |
| `gitDiffWithBranch` | `git_diff_with_branch` | `direct` | `commands/folders.rs` | contexts, lib |
| `gitShowDiff` | `git_show_diff` | `direct` | `commands/folders.rs` | contexts, lib |
| `gitShowFile` | `git_show_file` | `direct` | `commands/folders.rs` | components/layout, contexts, lib |
| `gitShowFileBase64` | `git_show_file_base64` | `direct` | `commands/folders.rs` | lib |
| `gitIsTracked` | `git_is_tracked` | `direct` | `commands/folders.rs` | contexts, lib |
| `gitCommit` | `git_commit` | `core` | `commands/folders.rs` | components/layout, lib |
| `gitRollbackFile` | `git_rollback_file` | `direct` | `commands/folders.rs` | components/layout, lib |
| `gitAddFiles` | `git_add_files` | `direct` | `commands/folders.rs` | components/layout, lib |

### Workspace folder links (multi-folder workspace)

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `listFolderLinks` | `list_folder_links` | `core` | `commands/folder_links.rs` | components/layout, lib |
| `previewFolderLinks` | `preview_folder_links` | `core` | `commands/folder_links.rs` | components/layout, lib |
| `createFolderLinks` | `create_folder_links` | `core` | `commands/folder_links.rs` | components/layout, lib |
| `renameFolderLink` | `rename_folder_link` | `core` | `commands/folder_links.rs` | components/layout, lib |
| `repairFolderLink` | `repair_folder_link` | `core` | `commands/folder_links.rs` | components/layout, lib |
| `removeFolderLink` | `remove_folder_link` | `core` | `commands/folder_links.rs` | components/layout, lib |

### Conversation canvas

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `canvasListBoards` | `canvas_list_boards` | `core` | `commands/canvas.rs` | stores |
| `canvasCreateBoard` | `canvas_create_board` | `core` | `commands/canvas.rs` | components/canvas |
| `canvasUpdateBoard` | `canvas_update_board` | `core` | `commands/canvas.rs` | components/canvas |
| `canvasDeleteBoard` | `canvas_delete_board` | `core` | `commands/canvas.rs` | components/canvas |
| `canvasListNodes` | `canvas_list_nodes` | `core` | `commands/canvas.rs` | stores |
| `canvasCreateNode` | `canvas_create_node` | `core` | `commands/canvas.rs` | components/canvas |
| `canvasGroupIntoRegion` | `canvas_group_into_region` | `core` | `commands/canvas.rs` | components/canvas |
| `canvasUpdateNode` | `canvas_update_node` | `core` | `commands/canvas.rs` | components/canvas |
| `canvasMoveNodes` | `canvas_move_nodes` | `core` | `commands/canvas.rs` | components/canvas |
| `canvasDetachMember` | `canvas_detach_member` | `core` | `commands/canvas.rs` | components/canvas |
| `canvasDeleteNode` | `canvas_delete_node` | `core` | `commands/canvas.rs` | components/canvas |
| `canvasDeleteNodes` | `canvas_delete_nodes` | `core` | `commands/canvas.rs` | components/canvas |
| `openFolder` | `open_folder` | `core` | `commands/folders.rs` | components/conversations, components/layout, components/settings, lib, stores |
| `openInCode` | `open_in_code` | `core` | `commands/open_in.rs` | components/conversations, components/layout |
| `openWorktreeFolder` | `open_worktree_folder` | `core` | `commands/folders.rs` | components/layout, hooks, stores |
| `resolveWorktreeFolder` | `resolve_worktree_folder` | `core` | `commands/folders.rs` | hooks |
| `openCommitWindow` | `open_commit_window` | `direct` | `commands/windows.rs` | components/layout, hooks, lib |
| `openSettingsWindow` | `open_settings_window` | `direct` | `commands/windows.rs` | app/pet, components/chat, components/conversations, components/files, components/forge, components/layout, components/settings, contexts, hooks, lib |
| `openImportSessionsWindow` | `open_import_sessions_window` | `direct` | `commands/windows.rs` | components/conversations |
| `openProjectBootWindow` | `open_project_boot_window` | `direct` | `commands/windows.rs` | components/conversations, components/layout |
| `openFolderInWorkspace` | `open_folder_in_workspace` | `core` | `commands/folders.rs` | components/project-boot |
| `detectPackageManager` | `detect_package_manager` | `direct` | `commands/project_boot.rs` | components/project-boot |
| `createShadcnProject` | `create_shadcn_project` | `direct` | `commands/project_boot.rs` | components/project-boot |
| `detectHyperframesSkills` | `detect_hyperframes_skills` | `direct` | `commands/project_boot.rs` | components/project-boot |
| `installHyperframesSkills` | `install_hyperframes_skills` | `direct` | `commands/project_boot.rs` | components/project-boot |
| `createHyperframesProject` | `create_hyperframes_project` | `direct` | `commands/project_boot.rs` | components/project-boot |

### Conversation CRUD commands

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `createConversation` | `create_conversation` | `core` | `commands/conversations.rs` | components/canvas, components/conversations, lib |
| `createChatConversation` | `create_chat_conversation` | `core` | `commands/conversations.rs` | components/canvas, components/conversations, lib |
| `createChatDir` | `create_chat_dir` | `core` | `commands/conversations.rs` | components/canvas, components/conversations, lib |
| `updateConversationStatus` | `update_conversation_status` | `core` | `commands/conversations.rs` | components/conversations, lib |
| `updateConversationTitle` | `update_conversation_title` | `core` | `commands/conversations.rs` | components/conversations, lib |
| `updateConversationPinned` | `update_conversation_pinned` | `core` | `commands/conversations.rs` | components/conversations |
| `deleteConversation` | `delete_conversation` | `core` | `commands/conversations.rs` | components/conversations, lib, stores |

### Folder command management

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `listFolderCommands` | `list_folder_commands` | `direct` | `commands/folder_commands.rs` | components/layout, components/tasks, lib |
| `createFolderCommand` | `create_folder_command` | `direct` | `commands/folder_commands.rs` | components/layout, lib |
| `updateFolderCommand` | `update_folder_command` | `direct` | `commands/folder_commands.rs` | components/layout, lib |
| `deleteFolderCommand` | `delete_folder_command` | `direct` | `commands/folder_commands.rs` | components/layout, lib |
| `reorderFolderCommands` | `reorder_folder_commands` | `direct` | `commands/folder_commands.rs` | components/layout, lib |
| `bootstrapFolderCommandsFromPackageJson` | `bootstrap_folder_commands_from_package_json` | `direct` | `commands/folder_commands.rs` | components/layout, lib |

### Quick message management

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `quickMessagesList` | `quick_messages_list` | `direct` | `commands/quick_messages.rs` | components/chat, components/settings |
| `quickMessagesCreate` | `quick_messages_create` | `direct` | `commands/quick_messages.rs` | components/settings |
| `quickMessagesUpdate` | `quick_messages_update` | `direct` | `commands/quick_messages.rs` | components/settings |
| `quickMessagesDelete` | `quick_messages_delete` | `direct` | `commands/quick_messages.rs` | components/settings |
| `quickMessagesReorder` | `quick_messages_reorder` | `direct` | `commands/quick_messages.rs` | components/settings |

### Token usage dashboard

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `tokenUsageReport` | `token_usage_report` | `core` | `commands/token_usage.rs` | components/token-usage |
| `tokenUsageFacets` | `token_usage_facets` | `core` | `commands/token_usage.rs` | components/token-usage |
| `tokenUsageStatus` | `token_usage_status` | `core` | `commands/token_usage.rs` | components/token-usage |
| `tokenUsageSync` | `token_usage_sync` | `core` | `commands/token_usage.rs` | components/token-usage |

### Automations

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `automationList` | `automation_list` | `core` | `commands/automation.rs` | contexts |
| `automationGet` | `automation_get` | `core` | `commands/automation.rs` | — |
| `automationRuns` | `automation_runs` | `core` | `commands/automation.rs` | components/automations |
| `automationCreate` | `automation_create` | `core` | `commands/automation.rs` | components/automations |
| `automationUpdate` | `automation_update` | `core` | `commands/automation.rs` | components/automations |
| `automationSetEnabled` | `automation_set_enabled` | `core` | `commands/automation.rs` | components/automations |
| `automationDelete` | `automation_delete` | `core` | `commands/automation.rs` | components/automations |
| `automationMarkSeen` | `automation_mark_seen` | `core` | `commands/automation.rs` | components/automations |
| `automationComputeNextRun` | `automation_compute_next_run` | `core` | `commands/automation.rs` | components/automations |
| `automationRunNow` | `automation_run_now` | `core` | `commands/automation.rs` | components/automations |
| `automationCancelRun` | `automation_cancel_run` | `core` | `commands/automation.rs` | components/automations |

### Work tasks

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `workTaskList` | `work_task_list` | `core` | `commands/work_task.rs` | contexts |
| `workTaskGet` | `work_task_get` | `core` | `commands/work_task.rs` | — |
| `workTaskEvents` | `work_task_events` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskCreate` | `work_task_create` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskUpdate` | `work_task_update` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskReorder` | `work_task_reorder` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskDelete` | `work_task_delete` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskStart` | `work_task_start` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskRetry` | `work_task_retry` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskRequeue` | `work_task_requeue` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskSchedule` | `work_task_schedule` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskReturn` | `work_task_return` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskCancel` | `work_task_cancel` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskMerge` | `work_task_merge` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskDeliverPr` | `work_task_deliver_pr` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskMergeUnqueue` | `work_task_merge_unqueue` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskComplete` | `work_task_complete` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskArchive` | `work_task_archive` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskCleanup` | `work_task_cleanup` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskDiff` | `work_task_diff` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskChangedFiles` | `work_task_changed_files` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskSettingsEffective` | `work_task_settings_effective` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskSettingsGet` | `work_task_settings_get` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskSettingsGetOwn` | `work_task_settings_get_own` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskSettingsSet` | `work_task_settings_set` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskSettingsDelete` | `work_task_settings_delete` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskTemplateList` | `work_task_template_list` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskTemplateSave` | `work_task_template_save` | `core` | `commands/work_task.rs` | components/tasks |
| `workTaskTemplateDelete` | `work_task_template_delete` | `core` | `commands/work_task.rs` | components/tasks |

### Directory browser (for web/server mode)

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `getHomeDirectory` | `get_home_directory` | `direct` | `commands/folders.rs` | components/message, components/shared, lib |
| `listDirectoryEntries` | `list_directory_entries` | `direct` | `commands/folders.rs` | components/message, components/shared, lib |
| `listDirectoryWithFiles` | `list_directory_with_files` | `direct` | `commands/folders.rs` | components/shared, contexts |
| `isEmptyAttachmentError` | — | — | — | components/chat |
| `uploadAttachment` | `remote_upload_attachment` | `desktop shell` | `commands/remote_proxy.rs` | components/chat |
| `uploadLocalPathToRemote` | `read_local_file_for_upload` | `desktop shell` | `commands/remote_proxy.rs` | components/chat |
|  | `remote_upload_attachment` | `desktop shell` | `commands/remote_proxy.rs` |  |

### Workspace file upload / download

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `isWorkspaceFileApiAvailable` | — | — | — | components/message |
| `uploadWorkspaceFile` | — | — | — | components/layout |
| `uploadWorkspaceLocalPathsToRemote` | `remote_upload_workspace_paths` | `desktop shell` | `commands/remote_proxy.rs` | components/layout |
| `listenWorkspaceTransferProgress` | — | — | — | components/layout |
| `cancelWorkspaceTransfer` | `remote_cancel_workspace_transfer` | `desktop shell` | `commands/remote_proxy.rs` | components/layout |
| `isUploadAbortError` | — | — | — | components/layout |
| `downloadWorkspaceFile` | — | — | — | components/layout, components/message |
| `downloadWorkspaceDir` | — | — | — | components/layout |

### File tree and git log commands

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `getFileTree` | `get_file_tree` | `direct` | `commands/folders.rs` | components/files, components/layout, lib |
| `listWorkspaceFiles` | `list_workspace_files` | `direct` | `commands/folders.rs` | hooks |
| `startWorkspaceStateStream` | `start_workspace_state_stream` | `core` | `commands/workspace_state.rs` | hooks, lib |
| `stopWorkspaceStateStream` | `stop_workspace_state_stream` | `core` | `commands/workspace_state.rs` | hooks, lib |
| `getWorkspaceSnapshot` | `get_workspace_snapshot` | `core` | `commands/workspace_state.rs` | hooks, lib |
| `readFileBase64` | `read_file_base64` | `direct` | `commands/folders.rs` | components/chat, components/files, components/message, contexts, hooks, lib |
| `readWorkspaceFileBase64` | `read_workspace_file_base64` | `direct` | `commands/folders.rs` | components/ai-elements, components/files, components/message |
| `readFilePreview` | `read_file_preview` | `direct` | `commands/folders.rs` | components/layout, contexts, lib |
| `readFileForEdit` | `read_file_for_edit` | `direct` | `commands/folders.rs` | contexts, hooks, lib |
| `saveFileContent` | `save_file_content` | `direct` | `commands/folders.rs` | contexts, lib |
| `saveFileCopy` | `save_file_copy` | `direct` | `commands/folders.rs` | contexts, lib |
| `renameFileTreeEntry` | `rename_file_tree_entry` | `direct` | `commands/folders.rs` | components/layout, lib |
| `moveFileTreeEntry` | `move_file_tree_entry` | `direct` | `commands/folders.rs` | components/layout |
| `deleteFileTreeEntry` | `delete_file_tree_entry` | `direct` | `commands/folders.rs` | components/layout, lib |
| `createFileTreeEntry` | `create_file_tree_entry` | `direct` | `commands/folders.rs` | components/layout, lib |
| `gitLog` | `git_log` | `direct` | `commands/folders.rs` | components/chat, components/layout, lib |
| `gitCurrentUser` | `git_current_user` | `direct` | `commands/folders.rs` | components/layout |
| `gitCommitFiles` | `git_commit_files` | `direct` | `commands/folders.rs` | components/layout |
| `gitSearchAuthors` | `git_search_authors` | `direct` | `commands/folders.rs` | components/layout |
| `gitCommitBranches` | `git_commit_branches` | `direct` | `commands/folders.rs` | components/layout, lib |
| `gitReset` | `git_reset` | `direct` | `commands/folders.rs` | components/layout, lib |

### Terminal commands

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `terminalSpawn` | `terminal_spawn` | `direct` | `commands/terminal.rs` | components/terminal, lib |
| `terminalWrite` | `terminal_write` | `direct` | `commands/terminal.rs` | components/terminal, lib, lib/terminal |
| `terminalResize` | `terminal_resize` | `direct` | `commands/terminal.rs` | components/terminal, lib |
| `terminalSnapshot` | `terminal_snapshot` | `direct` | `commands/terminal.rs` | components/terminal |
| `terminalKill` | `terminal_kill` | `direct` | `commands/terminal.rs` | components/layout, components/terminal, contexts, lib |
| `terminalList` | `terminal_list` | `direct` | `commands/terminal.rs` | lib |

### Web Server Management

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `startWebServer` | `start_web_server` | `web handler` | `web/mod.rs` | components/settings |
| `stopWebServer` | `stop_web_server` | `web handler` | `web/mod.rs` | components/settings |
| `getWebServerStatus` | `get_web_server_status` | `web handler` | `web/mod.rs` | components/settings |
| `getWebServiceConfig` | `get_web_service_config` | `web handler` | `web/mod.rs` | components/settings |
| `updateWebServiceConfig` | `update_web_service_config` | `core` | `web/mod.rs` | components/settings |
| `probeWebServicePort` | `probe_web_service_port` | `web handler` | `web/mod.rs` | components/settings |

### Chat Channels

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `listChatChannels` | `list_chat_channels` | `core` | `commands/chat_channel.rs` | components/settings |
| `createChatChannel` | `create_chat_channel` | `core` | `commands/chat_channel.rs` | components/settings |
| `updateChatChannel` | `update_chat_channel` | `core` | `commands/chat_channel.rs` | components/settings |
| `deleteChatChannel` | `delete_chat_channel` | `core` | `commands/chat_channel.rs` | components/settings |
| `saveChatChannelToken` | `save_chat_channel_token` | `core` | `commands/chat_channel.rs` | components/settings |
| `getChatChannelHasToken` | `get_chat_channel_has_token` | `core` | `commands/chat_channel.rs` | components/settings |
| `deleteChatChannelToken` | `delete_chat_channel_token` | `core` | `commands/chat_channel.rs` | — |
| `connectChatChannel` | `connect_chat_channel` | `core` | `commands/chat_channel.rs` | components/settings |
| `disconnectChatChannel` | `disconnect_chat_channel` | `core` | `commands/chat_channel.rs` | components/settings |
| `testChatChannel` | `test_chat_channel` | `core` | `commands/chat_channel.rs` | components/settings |
| `getChatChannelStatus` | `get_chat_channel_status` | `core` | `commands/chat_channel.rs` | components/settings |
| `listChatChannelMessages` | `list_chat_channel_messages` | `core` | `commands/chat_channel.rs` | — |
| `getChatCommandPrefix` | `get_chat_command_prefix` | `core` | `commands/chat_channel.rs` | components/settings |
| `setChatCommandPrefix` | `set_chat_command_prefix` | `core` | `commands/chat_channel.rs` | components/settings |
| `getChatEventFilter` | `get_chat_event_filter` | `core` | `commands/chat_channel.rs` | components/settings |
| `setChatEventFilter` | `set_chat_event_filter` | `core` | `commands/chat_channel.rs` | components/settings |
| `getChatEventWebhooks` | `get_chat_event_webhooks` | `core` | `commands/chat_channel.rs` | components/settings |
| `setChatEventWebhooks` | `set_chat_event_webhooks` | `core` | `commands/chat_channel.rs` | components/settings |
| `getChatMessageLanguage` | `get_chat_message_language` | `core` | `commands/chat_channel.rs` | components/settings |
| `setChatMessageLanguage` | `set_chat_message_language` | `core` | `commands/chat_channel.rs` | components/settings |

### WeChat QR Code Auth

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `weixinGetQrcode` | `weixin_get_qrcode` | `core` | `commands/chat_channel.rs` | components/settings |
| `weixinCheckQrcode` | `weixin_check_qrcode` | `core` | `commands/chat_channel.rs` | components/settings |

### Model Providers

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `listModelProviders` | `list_model_providers` | `core` | `commands/model_provider.rs` | components/settings |
| `createModelProvider` | `create_model_provider` | `core` | `commands/model_provider.rs` | components/settings |
| `updateModelProvider` | `update_model_provider` | `core` | `commands/model_provider.rs` | components/settings, lib |
| `deleteModelProvider` | `delete_model_provider` | `core` | `commands/model_provider.rs` | components/settings |

### Delegation settings

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `getDelegationSettings` | `get_delegation_settings` | `direct` | `commands/delegation.rs` | components/settings |
| `setDelegationSettings` | `set_delegation_settings` | `core` | `commands/delegation.rs` | components/settings |

### codeg-mcp service status

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `getCodegMcpServiceStatus` | `get_codeg_mcp_service_status` | `direct` | `commands/mcp_service.rs` | components/layout |
| `startCodegMcpService` | `start_codeg_mcp_service` | `core` | `commands/mcp_service.rs` | components/layout |
| `setCodegMcpToolGroup` | `set_codeg_mcp_tool_group` | `core` | `commands/mcp_service.rs` | components/layout |

### Live feedback settings + submit

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `getFeedbackSettings` | `get_feedback_settings` | `direct` | `commands/feedback.rs` | components/settings, hooks |
| `setFeedbackSettings` | `set_feedback_settings` | `core` | `commands/feedback.rs` | components/settings |
| `submitSessionFeedback` | `submit_session_feedback` | `web handler` | `commands/feedback.rs` | hooks |

### Ask-user-question settings

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `getQuestionSettings` | `get_question_settings` | `direct` | `commands/question.rs` | components/settings |
| `setQuestionSettings` | `set_question_settings` | `core` | `commands/question.rs` | components/settings |

### Get-session-info settings

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `getSessionInfoSettings` | `get_session_info_settings` | `direct` | `commands/session_info.rs` | components/settings |
| `setSessionInfoSettings` | `set_session_info_settings` | `core` | `commands/session_info.rs` | components/settings |

### Built-in browser tools settings

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `getBrowserToolsSettings` | `get_browser_tools_settings` | `direct` | `commands/browser_tools.rs` | components/settings |
| `setBrowserToolsSettings` | `set_browser_tools_settings` | `core` | `commands/browser_tools.rs` | components/settings |

### Create-from-chat (chat authoring) settings

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `getChatAuthoringSettings` | `get_chat_authoring_settings` | `direct` | `commands/chat_authoring.rs` | components/settings |
| `setChatAuthoringSettings` | `set_chat_authoring_settings` | `core` | `commands/chat_authoring.rs` | components/settings |
| `describeAgentOptions` | `acp_describe_agent_options` | `core` | `commands/acp.rs` | components/automations, components/settings, lib/transport |

### Backup & restore

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `listenBackupProgress` | — | — | — | components/settings |
| `cancelBackup` | `backup_cancel` | `web handler` | `commands/backup/mod.rs` | components/settings |
| `exportBackupDesktop` | `backup_create` | `desktop shell` | `commands/backup/mod.rs` | components/settings |
| `exportBackupWeb` | `backup_create_ticket` | `route only` | — | components/settings |
| `uploadBackupWeb` | — | — | — | components/settings |
| `prepareBackupSourceDesktop` | `backup_prepare_source` | `web handler` | `commands/backup/mod.rs` | components/settings |
| `prepareBackupSourceWeb` | `backup_prepare_source` | `web handler` | `commands/backup/mod.rs` | components/settings |
| `releaseBackupSource` | `backup_release_source` | `web handler` | `commands/backup/mod.rs` | components/settings |
| `stageRestoreDesktop` | `backup_restore_stage` | `web handler` | `commands/backup/mod.rs` | components/settings |
| `stageRestoreWeb` | `backup_restore_stage` | `web handler` | `commands/backup/mod.rs` | components/settings |
| `scanExternalConflicts` | `backup_scan_external_conflicts` | `web handler` | `commands/backup/mod.rs` | components/settings |
| `backupActiveAgents` | `backup_active_agents` | `web handler` | `commands/backup/mod.rs` | components/settings |
| `listSafetySnapshots` | `backup_list_safety_snapshots` | `web handler` | `commands/backup/mod.rs` | components/settings |
| `rollbackToSnapshot` | `backup_rollback` | `web handler` | `commands/backup/mod.rs` | components/settings |
| `discardPendingRestore` | `backup_discard_pending` | `web handler` | `commands/backup/mod.rs` | components/settings |

### Forge workbench (Issues/PR)

| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |
|---|---|---|---|---|
| `folderForgeRemote` | `folder_forge_remote` | `core` | `commands/forge.rs` | components/forge |
| `forgeListIssues` | `forge_list_issues` | `core` | `commands/forge.rs` | components/forge |
| `forgeTabCount` | `forge_tab_count` | `core` | `commands/forge.rs` | components/forge |
| `forgeListLabels` | `forge_list_labels` | `core` | `commands/forge.rs` | components/forge |
| `forgeListComments` | `forge_list_comments` | `core` | `commands/forge.rs` | components/forge |
| `forgeCreateComment` | `forge_create_comment` | `core` | `commands/forge.rs` | components/forge |
| `forgeSetItemState` | `forge_set_item_state` | `core` | `commands/forge.rs` | components/forge |
| `forgeCreateIssue` | `forge_create_issue` | `core` | `commands/forge.rs` | components/forge |
| `forgeChangeDetail` | `forge_change_detail` | `core` | `commands/forge.rs` | components/forge |
| `forgeChangeFiles` | `forge_change_files` | `core` | `commands/forge.rs` | components/forge |
| `forgeIdentity` | `forge_identity` | `core` | `commands/forge.rs` | components/forge |
| `forgeMergeOptions` | `forge_merge_options` | `core` | `commands/forge.rs` | components/forge |
| `forgeMergeChange` | `forge_merge_change` | `core` | `commands/forge.rs` | components/forge |
| `workTaskCreateFromForge` | `work_task_create_from_forge` | `core` | `commands/forge.rs` | components/forge |
| `workTaskLookupBySource` | `work_task_lookup_by_source` | `core` | `commands/forge.rs` | components/forge |
| `forgeSettingsGet` | `forge_settings_get` | `core` | `commands/forge.rs` | components/forge |
| `forgeSettingsSet` | `forge_settings_set` | `core` | `commands/forge.rs` | components/forge |

## `api.ts` 没有调用到的 Tauri 命令

这些命令由别处调用（其他 TS 模块直接走 transport、桌宠和浮层窗口、或只在桌面壳内部使用）。

| 命令 | 可达方式 | Rust 位置 |
|---|---|---|
| `add_folder_to_history` | `core` | `commands/folders.rs` |
| `app_update_state` | `web handler` | `commands/app_update.rs` |
| `background_clear` | `core` | `commands/background.rs` |
| `background_market_asset` | `core` | `commands/background.rs` |
| `background_market_download` | `core` | `commands/background.rs` |
| `background_market_search` | `core` | `commands/background.rs` |
| `background_read` | `core` | `commands/background.rs` |
| `background_set` | `core` | `commands/background.rs` |
| `browser_agent_act` | `desktop shell` | `commands/browser.rs` |
| `browser_agent_capture` | `desktop shell` | `commands/browser.rs` |
| `browser_agent_console` | `desktop shell` | `commands/browser.rs` |
| `browser_agent_eval` | `desktop shell` | `commands/browser.rs` |
| `browser_agent_grant` | `desktop shell` | `commands/browser.rs` |
| `browser_agent_snapshot` | `desktop shell` | `commands/browser.rs` |
| `browser_answer_open_request` | `desktop shell` | `commands/browser.rs` |
| `browser_capabilities` | `desktop shell` | `commands/browser.rs` |
| `browser_clear_data` | `desktop shell` | `commands/browser.rs` |
| `browser_clear_downloads` | `desktop shell` | `commands/browser.rs` |
| `browser_close` | `desktop shell` | `commands/browser.rs` |
| `browser_doc_open` | `desktop shell` | `commands/browser.rs` |
| `browser_doc_set_mode` | `desktop shell` | `commands/browser.rs` |
| `browser_doc_state` | `desktop shell` | `commands/browser.rs` |
| `browser_eval_decide` | `desktop shell` | `commands/browser.rs` |
| `browser_find` | `desktop shell` | `commands/browser.rs` |
| `browser_freeze_frame` | `desktop shell` | `commands/browser.rs` |
| `browser_get_state` | `desktop shell` | `commands/browser.rs` |
| `browser_go_back` | `desktop shell` | `commands/browser.rs` |
| `browser_go_forward` | `desktop shell` | `commands/browser.rs` |
| `browser_list_downloads` | `desktop shell` | `commands/browser.rs` |
| `browser_list_services` | `desktop shell` | `commands/browser.rs` |
| `browser_list_tabs` | `desktop shell` | `commands/browser.rs` |
| `browser_navigate` | `desktop shell` | `commands/browser.rs` |
| `browser_open_devtools` | `desktop shell` | `commands/browser.rs` |
| `browser_open_tab` | `desktop shell` | `commands/browser.rs` |
| `browser_page_capture` | `desktop shell` | `commands/browser.rs` |
| `browser_page_console` | `desktop shell` | `commands/browser.rs` |
| `browser_pick_cancel` | `desktop shell` | `commands/browser.rs` |
| `browser_pick_element` | `desktop shell` | `commands/browser.rs` |
| `browser_reload` | `desktop shell` | `commands/browser.rs` |
| `browser_remove_profile` | `desktop shell` | `commands/browser.rs` |
| `browser_reveal_download` | `desktop shell` | `commands/browser.rs` |
| `browser_set_blank_page_theme` | `desktop shell` | `commands/browser.rs` |
| `browser_set_bounds` | `desktop shell` | `commands/browser.rs` |
| `browser_set_host_rules` | `desktop shell` | `commands/browser.rs` |
| `browser_set_sign_in_user_agent` | `desktop shell` | `commands/browser.rs` |
| `browser_set_visible` | `desktop shell` | `commands/browser.rs` |
| `browser_set_window_viewport` | `desktop shell` | `commands/browser.rs` |
| `browser_stop` | `desktop shell` | `commands/browser.rs` |
| `close_pet_panel` | `direct` | `commands/windows.rs` |
| `close_pet_window` | `direct` | `commands/windows.rs` |
| `computer_driver_info` | `core` | `commands/computer.rs` |
| `computer_driver_install` | `core` | `commands/computer.rs` |
| `computer_driver_uninstall` | `core` | `commands/computer.rs` |
| `computer_indicator_fit` | `desktop shell` | `commands/computer.rs` |
| `computer_list_shareable_windows` | `core` | `commands/computer.rs` |
| `computer_open_permission_settings` | `web handler` | `commands/computer.rs` |
| `computer_request_permission` | `core` | `commands/computer.rs` |
| `computer_reveal_helper` | `web handler` | `commands/computer.rs` |
| `computer_revoke_all` | `core` | `commands/computer.rs` |
| `computer_share_app` | `core` | `commands/computer.rs` |
| `computer_share_screen` | `core` | `commands/computer.rs` |
| `computer_share_window` | `core` | `commands/computer.rs` |
| `computer_share_windows` | `core` | `commands/computer.rs` |
| `computer_shared_state` | `core` | `commands/computer.rs` |
| `computer_status` | `core` | `commands/computer.rs` |
| `computer_stop` | `core` | `commands/computer.rs` |
| `computer_stop_key_status` | `core` | `commands/computer.rs` |
| `computer_window_thumbnail` | `core` | `commands/computer.rs` |
| `config_sync_apply_rollback` | `web handler` | `commands/config_sync/mod.rs` |
| `config_sync_download_apply` | `web handler` | `commands/config_sync/mod.rs` |
| `config_sync_export_content` | `web handler` | `commands/config_sync/mod.rs` |
| `config_sync_export_file` | `desktop shell` | `commands/config_sync/mod.rs` |
| `config_sync_get_settings` | `web handler` | `commands/config_sync/mod.rs` |
| `config_sync_get_state` | `web handler` | `commands/config_sync/mod.rs` |
| `config_sync_import_content` | `web handler` | `commands/config_sync/mod.rs` |
| `config_sync_import_file` | `desktop shell` | `commands/config_sync/mod.rs` |
| `config_sync_list_rollbacks` | `web handler` | `commands/config_sync/mod.rs` |
| `config_sync_peek_content` | `web handler` | `commands/config_sync/mod.rs` |
| `config_sync_peek_file` | `desktop shell` | `commands/config_sync/mod.rs` |
| `config_sync_peek_remote` | `web handler` | `commands/config_sync/mod.rs` |
| `config_sync_test_connection` | `web handler` | `commands/config_sync/mod.rs` |
| `config_sync_update_settings` | `web handler` | `commands/config_sync/mod.rs` |
| `config_sync_upload_now` | `web handler` | `commands/config_sync/mod.rs` |
| `copy_files_to_clipboard` | `direct` | `commands/clipboard.rs` |
| `create_remote_workspace_connection` | `direct` | `commands/remote_workspace.rs` |
| `delete_remote_workspace_connection` | `direct` | `commands/remote_workspace.rs` |
| `focus_conversation` | `direct` | `commands/windows.rs` |
| `get_computer_tools_settings` | `direct` | `commands/computer_tools.rs` |
| `get_remote_workspace_connection` | `direct` | `commands/remote_workspace.rs` |
| `list_remote_workspace_connections` | `direct` | `commands/remote_workspace.rs` |
| `notification_identity` | `direct` | `commands/notification.rs` |
| `open_folder_window` | `direct` | `commands/windows.rs` |
| `open_pet_window` | `direct` | `commands/windows.rs` |
| `open_remote_workspace` | `direct` | `commands/remote_workspace.rs` |
| `open_system_notification_settings` | `direct` | `commands/notification.rs` |
| `perform_app_update` | `web handler` | `commands/app_update.rs` |
| `pet_add` | `core` | `commands/pet.rs` |
| `pet_celebrate` | `core` | `commands/pet.rs` |
| `pet_codex_import_available` | `core` | `commands/pet.rs` |
| `pet_delete` | `core` | `commands/pet.rs` |
| `pet_get` | `core` | `commands/pet.rs` |
| `pet_get_current_state` | `core` | `commands/pet.rs` |
| `pet_get_settings` | `core` | `commands/pet.rs` |
| `pet_import_codex` | `core` | `commands/pet.rs` |
| `pet_list` | `core` | `commands/pet.rs` |
| `pet_list_active_sessions` | `core` | `commands/pet.rs` |
| `pet_list_importable_codex` | `core` | `commands/pet.rs` |
| `pet_marketplace_asset` | `core` | `commands/pet.rs` |
| `pet_marketplace_install` | `core` | `commands/pet.rs` |
| `pet_marketplace_list` | `core` | `commands/pet.rs` |
| `pet_read_spritesheet` | `core` | `commands/pet.rs` |
| `pet_replace_sprite` | `core` | `commands/pet.rs` |
| `pet_save_window_state` | `core` | `commands/pet.rs` |
| `pet_set_active` | `core` | `commands/pet.rs` |
| `pet_show_context_menu` | `direct` | `commands/windows.rs` |
| `pet_update_meta` | `core` | `commands/pet.rs` |
| `pet_window_record_position` | `direct` | `commands/windows.rs` |
| `remote_download_workspace_dir` | `desktop shell` | `commands/remote_proxy.rs` |
| `remote_download_workspace_file` | `desktop shell` | `commands/remote_proxy.rs` |
| `remote_http_call` | `desktop shell` | `commands/remote_proxy.rs` |
| `remote_ws_send_text` | `core` | `commands/remote_proxy.rs` |
| `remote_ws_subscribe` | `desktop shell` | `commands/remote_proxy.rs` |
| `remote_ws_unsubscribe` | `desktop shell` | `commands/remote_proxy.rs` |
| `reorder_remote_workspace_connections` | `direct` | `commands/remote_workspace.rs` |
| `resize_pet_panel` | `direct` | `commands/windows.rs` |
| `restart_app` | `web handler` | `commands/app_update.rs` |
| `save_binary_file` | `direct` | `commands/file_io.rs` |
| `save_text_file` | `direct` | `commands/file_io.rs` |
| `send_notification` | `direct` | `commands/notification.rs` |
| `set_computer_tools_enabled` | `core` | `commands/computer_tools.rs` |
| `set_computer_tools_preferences` | `core` | `commands/computer_tools.rs` |
| `set_computer_tools_settings` | `core` | `commands/computer_tools.rs` |
| `set_tray_locale` | `direct` | `commands/windows.rs` |
| `take_pending_deep_link` | `direct` | `deep_link.rs` |
| `take_workspace_restore_failures` | `desktop shell` | `commands/workspace_windows.rs` |
| `test_remote_workspace_connection` | `direct` | `commands/remote_workspace.rs` |
| `toggle_pet_panel` | `direct` | `commands/windows.rs` |
| `update_appearance_mode` | `direct` | `commands/windows.rs` |
| `update_remote_workspace_connection` | `direct` | `commands/remote_workspace.rs` |
| `update_traffic_light_position` | `direct` | `commands/windows.rs` |
| `work_task_attention_count` | `core` | `commands/work_task.rs` |
| `work_task_start_all` | `core` | `commands/work_task.rs` |

## 事件通道

形如 `xxx://yyy` 的字符串字面量。左列在 Rust 侧出现，右列是前端里提到它的位置。ACP 流式事件走 `acp://event`，在核心内部由 `InternalEventBus` 和每个连接自己的事件流承载。

| 通道 | Rust 位置 | 前端位置 |
|---|---|---|
| `acp://event` | `web/event_bridge.rs` | contexts |
| `app://acp-agents-updated` | `commands/acp.rs` | hooks |
| `app://agent-install` | `commands/acp.rs`, `pet_state_mapper.rs` | hooks |
| `app://close-request` | `commands/system_settings.rs` | lib |
| `app://close-shortcut` | `app_menu.rs` | lib |
| `app://language-settings-updated` | `commands/system_settings.rs` | components |
| `app://officecli-install` | `commands/office_tools.rs` | hooks |
| `app://opencode-plugin-install` | `acp/opencode_plugins.rs` | hooks |
| `app://terminal-settings-updated` | `commands/system_settings.rs` | contexts |
| `automation://changed` | `web/event_bridge.rs` | components/automations, contexts |
| `backup://progress` | `commands/backup/manifest.rs` | lib |
| `browser-tools-settings://changed` | `web/event_bridge.rs` | lib |
| `browser://agent-activity` | `browser/agent.rs` | lib/browser |
| `browser://agent-grant` | `browser/agent.rs` | lib/browser |
| `browser://closed` | `browser/types.rs` | lib/browser |
| `browser://console-errors` | `browser/types.rs` | lib/browser |
| `browser://devtools-closed` | `browser/types.rs` | lib/browser |
| `browser://doc-state` | `browser/types.rs` | lib/browser |
| `browser://download` | `browser/downloads.rs` | lib/browser |
| `browser://egress` | `browser/types.rs` | lib/browser |
| `browser://eval-request` | `browser/confirm.rs` | lib/browser |
| `browser://navigation-blocked` | `browser/types.rs` | lib/browser |
| `browser://open-request` | `browser/types.rs` | lib/browser |
| `browser://popup` | `browser/types.rs` | lib/browser |
| `browser://service-detected` | `browser/types.rs` | lib/browser |
| `browser://shortcut` | `browser/types.rs` | lib/browser |
| `browser://state` | `browser/types.rs` | lib/browser |
| `browser://telemetry` | `browser/channel.rs` | lib/browser |
| `canvas-board://changed` | `commands/canvas.rs` | lib |
| `canvas://changed` | `commands/canvas.rs` | lib |
| `chat-authoring-settings://changed` | `web/event_bridge.rs` | lib |
| `chat-channel://status` | `chat_channel/manager.rs` | components/settings |
| `computer-tools-settings://changed` | `web/event_bridge.rs` | lib/computer |
| `computer://agent-activity` | `computer/agent.rs` | lib/computer |
| `computer://agent-grant` | `computer/agent.rs` | lib/computer |
| `computer://backend-status` | `computer/events.rs` | lib/computer |
| `computer://driver` | `computer/events.rs` | lib/computer |
| `computer://marker` | `computer/marker.rs` | lib/computer |
| `computer://state` | `computer/events.rs` | lib/computer |
| `computer://stop-key` | `computer/events.rs` | lib/computer |
| `config-sync://status` | `commands/config_sync/auto_sync.rs` | lib |
| `conversation-tag://changed` | `web/event_bridge.rs` | lib |
| `conversation://changed` | `web/event_bridge.rs` | lib |
| `conversations://bulk-changed` | `web/event_bridge.rs` | components/token-usage, lib |
| `delegation-settings://changed` | `web/event_bridge.rs` | lib |
| `feedback-settings://changed` | `web/event_bridge.rs` | lib |
| `folder-group://changed` | `web/event_bridge.rs` | lib |
| `folder://changed` | `web/event_bridge.rs` | lib |
| `folder://git-branch-changed` | — | components/layout, hooks |
| `folder://git-commit-succeeded` | `commands/folders.rs`, `pet_state_mapper.rs` | components/layout |
| `folder://git-push-succeeded` | `commands/folders.rs`, `pet_state_mapper.rs` | components/layout |
| `folder://links-changed` | `commands/folder_links.rs` | lib |
| `folder://merge-aborted` | `commands/windows.rs`, `pet_state_mapper.rs` | components/layout, components/merge |
| `folder://merge-completed` | — | components/layout, components/merge |
| `folder://merge-conflict-resolved` | — | components/layout, components/merge |
| `folder://open-in-workspace` | `commands/folders.rs`, `web/event_bridge.rs` | lib |
| `folder://workspace-state-event` | `workspace_state/mod.rs` | hooks |
| `import-scan://progress` | `web/event_bridge.rs` | lib |
| `log-settings://changed` | `logging/mod.rs` | lib |
| `logs://appended` | `logging/mod.rs` | lib |
| `pet://active-changed` | `commands/pet.rs` | app/pet |
| `pet://hover-enter` | `commands/windows.rs` | app/pet |
| `pet://hover-leave` | `commands/windows.rs` | app/pet |
| `pet://menu-action` | `lib.rs` | app/pet |
| `pet://oneshot` | `commands/pet.rs`, `pet_state_mapper.rs` | app/pet |
| `pet://sessions` | `pet_sessions.rs` | app/pet |
| `pet://state` | `pet_state_mapper.rs` | app/pet |
| `push://retarget-branch` | `commands/windows.rs` | components/layout |
| `question-settings://changed` | `web/event_bridge.rs` | — |
| `session-info-settings://changed` | `web/event_bridge.rs` | — |
| `tabs://changed` | `web/event_bridge.rs` | lib |
| `task://changed` | `web/event_bridge.rs` | components/forge, components/tasks, contexts |
| `terminal://exit/{}` | `terminal/manager.rs` | — |
| `terminal://output/{}` | `terminal/manager.rs` | — |
| `token-usage-sync://progress` | `web/event_bridge.rs` | components/token-usage |
| `workspace://deep-link-pending` | `deep_link.rs` | components/workspace |
| `workspace://focus-conversation` | `commands/windows.rs` | components/workspace |
| `workspace://restore-failed` | `commands/workspace_windows.rs` | lib |
| `workspace://transfer-progress` | `workspace_transfer.rs` | lib |
