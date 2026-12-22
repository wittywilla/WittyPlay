// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A WebSocket that goes nowhere: one end for the stream to serve, the other for a viewer in this
//! program to read, with no network between. `sweep` uses it, to see what a viewer gets without a
//! browser.

use std::io;

use tokio::sync::mpsc;
use wittyplay_stream::wsv2::{WebSocket, WsMessage, WsRead, WsWrite};

/// One end.
pub struct MemWs {
    rx: mpsc::Receiver<WsMessage>,
    tx: mpsc::Sender<WsMessage>,
}

/// The reading half.
pub struct MemRead(mpsc::Receiver<WsMessage>);

/// The writing half.
pub struct MemWrite(mpsc::Sender<WsMessage>);

impl WsRead for MemRead {
    async fn recv(&mut self) -> Option<WsMessage> {
        self.0.recv().await
    }
}

impl WsWrite for MemWrite {
    async fn send(&mut self, m: WsMessage) -> io::Result<()> {
        self.0.send(m).await.map_err(|_| io::Error::other("closed"))
    }

    async fn close(&mut self, _reason: &str, _policy_violation: bool) {}
}

impl WebSocket for MemWs {
    type Reader = MemRead;
    type Writer = MemWrite;

    fn split(self) -> (MemRead, MemWrite) {
        (MemRead(self.rx), MemWrite(self.tx))
    }
}

/// A connected pair: what one sends the other reads.
pub fn pair() -> (MemWs, MemWs) {
    let (a_tx, b_rx) = mpsc::channel(1024);
    let (b_tx, a_rx) = mpsc::channel(1024);
    (MemWs { rx: a_rx, tx: a_tx }, MemWs { rx: b_rx, tx: b_tx })
}

#[cfg(test)]
mod tests {
    use super::*;
    use wittyplay_stream::wsv2::WsKind;

    #[tokio::test]
    async fn what_one_end_sends_the_other_reads() {
        let (a, b) = pair();
        let (mut a_read, mut a_write) = a.split();
        let (mut b_read, mut b_write) = b.split();
        a_write.send(WsMessage { kind: WsKind::Text, data: b"hello".to_vec() }).await.unwrap();
        b_write.send(WsMessage { kind: WsKind::Binary, data: vec![1, 2, 3] }).await.unwrap();
        let got = b_read.recv().await.unwrap();
        assert_eq!((got.kind, got.data), (WsKind::Text, b"hello".to_vec()));
        let got = a_read.recv().await.unwrap();
        assert_eq!((got.kind, got.data), (WsKind::Binary, vec![1, 2, 3]));
        drop(a_write);
        drop(a_read);
        assert!(b_write.send(WsMessage { kind: WsKind::Text, data: vec![] }).await.is_err(), "a closed end refuses");
    }
}
