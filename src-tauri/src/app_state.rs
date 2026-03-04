use std::sync::Arc;

use parking_lot::Mutex;
use tokio::sync::Mutex as AsyncMutex;

use crate::models::SyncStatus;
use crate::store::Store;

pub struct AppState {
    pub store: Arc<Store>,
    pub sync_status: Mutex<SyncStatus>,
    pub sync_gate: AsyncMutex<()>,
}

impl AppState {
    pub fn new(store: Arc<Store>) -> Self {
        Self {
            store,
            sync_status: Mutex::new(SyncStatus::default()),
            sync_gate: AsyncMutex::new(()),
        }
    }
}
