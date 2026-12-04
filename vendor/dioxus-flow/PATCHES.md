# dioxus-flow 0.1.3 — BotFlow patches

Upstream: https://github.com/XiangpengHao/dioxus-flow (`0.1.3`)

## WebView2 tile positioning

`src/flow.rs` `tile_style`: position tiles with `left`/`top` instead of
`transform: translate(...)`.

**Why:** On Windows WebView2, SVG edge tiles that used CSS `transform` plus
HTML `foreignObject` chrome intermittently painted at the flow origin (paths
look like detached leaf/wing blobs at the top of the canvas) while HTML nodes
kept their correct positions. Absolute `left`/`top` keeps tile placement in
layout, not the compositor transform path that WebView2 drops.
