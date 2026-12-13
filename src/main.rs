mod drop_permissions;
mod xml_config;
mod rewrite;
mod process;

use drop_permissions::drop_p;
use process::run_all_proxies;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

fn foo_main() {
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer())
        .init();
    run_all_proxies();
}

fn main() {
    drop_p(foo_main);
}

