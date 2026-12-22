'use strict';
// npm start: the app in its own window, the Rust one (window/), compiled the
// first time. Where that can't be had (no Rust, no WebKitGTK), and on OpenBSD,
// FreeBSD and macOS, a browser window without tabs or an address bar:
// scripts/app-window.js. CPW_APP_WINDOW=1 picks the second anywhere.
if (!['linux', 'win32'].includes(process.platform) || process.env.CPW_APP_WINDOW) require('./app-window.js');
else require('./rust.js').start();
