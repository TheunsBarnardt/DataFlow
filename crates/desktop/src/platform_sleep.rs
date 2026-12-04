//! Cross-platform async sleep (Tokio on native, gloo-timers on wasm).

pub async fn sleep(duration: std::time::Duration) {
    #[cfg(target_arch = "wasm32")]
    {
        let ms = duration.as_millis().min(u32::MAX as u128) as u32;
        gloo_timers::future::TimeoutFuture::new(ms).await;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        tokio::time::sleep(duration).await;
    }
}

/// Run `fut`, or return `Err(timeout_msg)` if it takes longer than `duration`.
/// Native reqwest already has timeouts; this mainly protects wasm `fetch` (no client timeout).
pub async fn with_timeout_result<T, E>(
    duration: std::time::Duration,
    timeout_msg: E,
    fut: impl std::future::Future<Output = Result<T, E>>,
) -> Result<T, E> {
    #[cfg(target_arch = "wasm32")]
    {
        use futures::future::{select, Either};
        let timeout = async {
            sleep(duration).await;
            Err(timeout_msg)
        };
        futures::pin_mut!(fut);
        futures::pin_mut!(timeout);
        match select(fut, timeout).await {
            Either::Left((result, _)) => result,
            Either::Right((result, _)) => result,
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = timeout_msg;
        let _ = duration;
        fut.await
    }
}
