pub mod ai_tasks;
pub mod lyrics;
pub mod stock;
pub mod todo;
pub mod wechat;

use crate::config::AppConfig;
use crate::local_api::{spawn_local_api, LocalApiContext};
use crate::model::StateHub;
use ai_tasks::AiHookStore;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use stock::StockQuoteStore;
use todo::TodoStore;
use wechat::WeChatStore;

pub struct CollectorRuntime {
    pub hub: Arc<StateHub>,
    pub cfg: Arc<RwLock<AppConfig>>,
    pub ai_hooks: Arc<AiHookStore>,
    pub stock_store: Arc<StockQuoteStore>,
    pub wechat_store: Arc<WeChatStore>,
    pub todo_store: Arc<TodoStore>,
    stop: Arc<AtomicBool>,
    handles: Vec<std::thread::JoinHandle<()>>,
}

impl CollectorRuntime {
    pub fn start(
        initial_cfg: AppConfig,
        data_dir: PathBuf,
        on_data_updated: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let hub = StateHub::new();
        let cfg = Arc::new(RwLock::new(initial_cfg.clone()));
        let stop = Arc::new(AtomicBool::new(false));
        let ai_hooks = Arc::new(AiHookStore::new(cfg.clone()));
        let stock_store = Arc::new(StockQuoteStore::new());
        let wechat_store = Arc::new(WeChatStore::new(cfg.clone()));
        let todo_store = Arc::new(TodoStore::load_or_create(
            data_dir.join("todos.toml"),
            cfg.clone(),
        ));

        // Publish initial todo snapshot immediately
        todo_store.refresh_snapshot(&hub);

        let mut handles = vec![
            lyrics::spawn_lyrics_collector(
                cfg.clone(),
                hub.clone(),
                data_dir.join("lyrics_cache"),
                stop.clone(),
                on_data_updated.clone(),
            ),
            stock::spawn_stock_collector(
                cfg.clone(),
                hub.clone(),
                stock_store.clone(),
                stop.clone(),
                on_data_updated.clone(),
            ),
            ai_tasks::spawn_ai_collector(
                cfg.clone(),
                hub.clone(),
                ai_hooks.clone(),
                stop.clone(),
                on_data_updated.clone(),
            ),
            wechat::spawn_wechat_collector(
                cfg.clone(),
                hub.clone(),
                wechat_store.clone(),
                stop.clone(),
                on_data_updated.clone(),
            ),
            todo::spawn_todo_collector(
                cfg.clone(),
                hub.clone(),
                todo_store.clone(),
                stop.clone(),
                on_data_updated.clone(),
            ),
        ];

        let api_ctx = Arc::new(LocalApiContext {
            hub: hub.clone(),
            ai_hooks: ai_hooks.clone(),
            wechat_store: wechat_store.clone(),
            todo_store: todo_store.clone(),
            on_data_updated: on_data_updated.clone(),
        });
        if let Some(h) = spawn_local_api(initial_cfg.local_api, api_ctx, stop.clone()) {
            handles.push(h);
        }

        Self {
            hub,
            cfg,
            ai_hooks,
            stock_store,
            wechat_store,
            todo_store,
            stop,
            handles,
        }
    }

    pub fn update_config(&self, new_cfg: AppConfig) {
        if let Ok(mut guard) = self.cfg.write() {
            *guard = new_cfg;
        }
        self.stock_store.request_immediate_refresh();
        self.todo_store.refresh_snapshot(&self.hub);
        self.wechat_store.refresh_snapshot(&self.hub);
    }

    pub fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        for h in self.handles.drain(..) {
            let _ = h.join();
        }
    }
}

impl Drop for CollectorRuntime {
    fn drop(&mut self) {
        self.shutdown();
    }
}
