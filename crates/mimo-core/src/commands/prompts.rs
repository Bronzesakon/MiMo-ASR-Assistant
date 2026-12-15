//! 提示词域命令（清单 F-06.3）：操作型 IPC，文档守护全部在 prompt_store 后端完成。
//! 禁止整份文档覆盖型命令；默认 ID、schema、数量与排序由后端守护。

use crate::AppState;

pub use crate::prompt_store::{PromptDocument, PromptEntry, MAX_PROMPTS};

/// 加载提示词文档；若存在一次性恢复/持久化提示，经事件转发给前端展示
pub async fn load_prompts(handle: std::sync::Arc<AppState>) -> Result<PromptDocument, String> {
    let repo = &handle.prompts;
    if let Some(notice) = repo.take_notice().await {
        // H-01：发射结构化 JSON，前端统一 JSON.parse 解析，避免普通字符串解析失败
        (handle.desktop.notice)(notice);
    }
    repo.load().await
}

/// 新建条目（插入首位；达上限返回可展示错误）
pub async fn create_prompt(
    handle: std::sync::Arc<AppState>,
    title: String,
    content: String,
) -> Result<PromptDocument, String> {
    handle.prompts
        .create(&title, &content)
        .await
}

/// 更新条目；默认项忽略标题修改
pub async fn update_prompt(
    handle: std::sync::Arc<AppState>,
    id: String,
    title: Option<String>,
    content: String,
) -> Result<PromptDocument, String> {
    handle.prompts
        .update(&id, title.as_deref(), &content)
        .await
}

/// 删除条目；默认项不可删；删除最近项同事务回退 builtin-default
pub async fn delete_prompt(handle: std::sync::Arc<AppState>, id: String) -> Result<PromptDocument, String> {
    handle.prompts.delete(&id).await
}

/// 重排序；ordered_ids 必须与当前 ID 集合完全相等
pub async fn reorder_prompts(
    handle: std::sync::Arc<AppState>,
    ordered_ids: Vec<String>,
) -> Result<PromptDocument, String> {
    handle.prompts
        .reorder(&ordered_ids)
        .await
}

/// 选择最近项；先原子持久化成功再返回新文档
pub async fn select_prompt(handle: std::sync::Arc<AppState>, id: String) -> Result<PromptDocument, String> {
    handle.prompts.select(&id).await
}

/// 返回内置默认提示词正文（F-06.5.9「恢复默认」专用）。
/// 默认正文常量全应用仅此一份（prompt_store::DEFAULT_POLISH_PROMPT），前端不得复制。
pub fn builtin_default_content() -> String {
    crate::prompt_store::DEFAULT_POLISH_PROMPT.to_string()
}

/// 打开提示词目录（只打开目录，不提供导入/导出/合并）
pub fn open_prompt_dir(handle: std::sync::Arc<AppState>) -> Result<(), String> {
    let dir = handle.prompts.dir().to_path_buf();
    if !dir.exists() {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(&dir)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::process::Command::new("open")
            .arg(&dir)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
