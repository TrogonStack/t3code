//! The web's `sideThreadKindOf`/`sideThreadComposer` from
//! `packages/client-runtime/src/sideThread.ts`, over the shell's lineage and creation source.

use crate::wire::Thread;
use crate::wire::generated::{Lineage, LineageRelationshipToParent, ThreadsEntry2CreationSource};

/// A thread that opens beside the one you are in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    SideChat,
    Subagent,
    ProviderSubagent,
}

impl Kind {
    /// A row that does not carry how the thread was created cannot tell a provider's own subagent
    /// from the app's.
    pub fn of(thread: &Thread) -> Option<Self> {
        Self::of_parts(&thread.lineage, thread.creation_source)
    }

    pub fn of_parts(
        lineage: &Lineage,
        creation_source: ThreadsEntry2CreationSource,
    ) -> Option<Self> {
        if lineage.side_chat == Some(true) && lineage.parent_thread_id.is_some() {
            return Some(Self::SideChat);
        }
        if lineage.relationship_to_parent != Some(LineageRelationshipToParent::Subagent) {
            return None;
        }
        Some(match creation_source {
            ThreadsEntry2CreationSource::Provider => Self::ProviderSubagent,
            _ => Self::Subagent,
        })
    }

    /// Provider-native children cannot receive messages; app-created side chats and subagents can.
    pub fn accepts_messages(self) -> bool {
        !matches!(self, Self::ProviderSubagent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lineage(
        parent: Option<&str>,
        relationship: Option<LineageRelationshipToParent>,
        side_chat: Option<bool>,
    ) -> Lineage {
        Lineage {
            parent_thread_id: parent.map(str::to_owned),
            relationship_to_parent: relationship,
            root_thread_id: "root".to_owned(),
            side_chat,
            side_chat_context_thread_id: None,
            workflow_step: None,
        }
    }

    #[test]
    fn classifies_like_the_web_side_thread_kind() {
        use LineageRelationshipToParent::{Fork, Subagent};
        use ThreadsEntry2CreationSource::{Provider, Web};

        assert_eq!(
            Kind::of_parts(&lineage(Some("parent"), Some(Fork), Some(true)), Web),
            Some(Kind::SideChat)
        );
        assert_eq!(
            Kind::of_parts(&lineage(Some("parent"), Some(Subagent), None), Web),
            Some(Kind::Subagent)
        );
        assert_eq!(
            Kind::of_parts(&lineage(Some("parent"), Some(Subagent), None), Provider),
            Some(Kind::ProviderSubagent)
        );
        assert_eq!(
            Kind::of_parts(&lineage(Some("parent"), Some(Fork), None), Web),
            None
        );
        assert_eq!(
            Kind::of_parts(&lineage(None, Some(Subagent), Some(true)), Provider),
            Some(Kind::ProviderSubagent)
        );
        assert!(!Kind::ProviderSubagent.accepts_messages());
        assert!(Kind::SideChat.accepts_messages());
        assert!(Kind::Subagent.accepts_messages());
    }
}
