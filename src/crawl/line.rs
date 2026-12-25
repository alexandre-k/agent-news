//! Home-line connection protection (re-exported from `gentle-crawl`).

pub use gentle_crawl::line::*;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::net::{Ipv4Addr, SocketAddr};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    /// Every name leads to this machine while the line is up. While it is down, to
    /// a multicast address, which the kernel itself answers with "Network is
    /// unreachable" (os error 101): the error a full line gives, and no packet sent.
    #[derive(Clone, Default)]
    pub(crate) struct FakeLine {
        pub down: Arc<AtomicBool>,
        /// Connections asked for (one lookup each).
        pub asked: Arc<AtomicUsize>,
    }

    impl reqwest::dns::Resolve for FakeLine {
        fn resolve(&self, _: reqwest::dns::Name) -> reqwest::dns::Resolving {
            self.asked.fetch_add(1, Ordering::SeqCst);
            let ip = if self.down.load(Ordering::SeqCst) { Ipv4Addr::new(224, 0, 0, 1) } else { Ipv4Addr::LOCALHOST };
            Box::pin(async move { Ok(Box::new(std::iter::once(SocketAddr::from((ip, 0)))) as reqwest::dns::Addrs) })
        }
    }

    impl FakeLine {
        pub fn client(&self, line: &Arc<Line>) -> reqwest::Client {
            crate::crawl::search::client(line).dns_resolver(Arc::new(self.clone())).no_proxy().build().unwrap()
        }
    }

    /// A line with pauses short enough for a test.
    pub(crate) fn quick(per_sec: f64) -> Line {
        let ms = Duration::from_millis;
        Line::with_pauses(per_sec, ms(300), ms(500), ms(200))
    }

    /// A site that answers every address with a small feed; returns its port.
    pub(crate) async fn site() -> u16 {
        const FEED: &str = "<rss><channel><title>S</title><item><title>Rates held</title><link>https://site.example.com/a</link></item></channel></rss>";
        let app = axum::Router::new()
            .route("/robots.txt", axum::routing::get(|| async { "" }))
            .fallback(|| async { ([("content-type", "application/rss+xml")], FEED) });
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        port
    }
}
