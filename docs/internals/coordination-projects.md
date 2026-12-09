# Coordination Projects

A **Coordination Project** gives a named effort its own conversation across one or more existing T3 Projects. _Ship checkout v2_ and _Retire checkout v1_ can both use Payments and Storefront. Their task lists, coordinators, and sidebar actions belong to the individual efforts.

## What “project” means

| Term                     | Meaning                                                                                                                                                                                                           |
| ------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Workspace project**    | The existing T3 **Project** rooted at a directory on one environment. Its repository configuration, instructions, and permissions govern work there. Use _workspace project_ where both meanings appear together. |
| **Coordination Project** | A named effort with its own identity, one coordinator, and a set of participating workspace projects from the same environment.                                                                                   |
| **Coordinator**          | The effort's durable T3 thread. It answers questions, launches independent task threads, and follows up on work already underway.                                                                                 |
| **Task thread**          | An ordinary T3 thread owned for execution by a participating workspace project and associated with the launching coordinator. It retains its own history, approvals, and lifecycle.                               |
| **Subagent**             | Work delegated within a thread. A task thread can launch its own subagents.                                                                                                                                       |

Use **New coordination project** for effort creation. **Open project conversation** refers to the existing checkout-scoped coordinator. **Settings → Projects** and `t3 project add` address workspace projects. Qualify _project_ wherever either interpretation would change the action. _Project thread_ alone can mean the coordinator or any thread running in a workspace project. [Workspace projects with several repositories](../user/multi-repo-projects.md)

## Ownership and navigation

```text
Ship checkout v2
├── Coordinator
├── Payments
│   └── Keep the checkout API compatible
└── Storefront
    └── Update the checkout form
```

The environment stores the effort and its workspace memberships. The effort owns its coordinator, including when it has a single participant. Every executable T3 thread needs a workspace binding, so the coordinator runs using the environment's managed Scratch project. Navigation derives its parent from the effort record. The breadcrumb therefore reads _Ship checkout v2 / Coordinator_.

A task carries its coordinator's thread ID alongside its execution workspace. This association groups tasks by effort and lets a coordinator open one alongside its own conversation. Thread lineage remains available for actual subagent and side-chat relationships. New task launches must target a participating workspace. The coordinator can omit the destination when the effort has just one participant. [T3 ownership boundaries](./01_architecture.md#ownership-boundaries)

Pin and snooze state lives on the effort. Pinning changes its order in navigation. Snoozing changes when it appears in the active list. The coordinator stays first within its effort and each worker keeps its own execution lifecycle. Effort completion is a separate lifecycle transition awaiting implementation. Marking the effort complete and deciding how that affects running tasks remain open design work.

## Coordination reference

Claude Projects illustrates the interaction T3 adopts here. A quick question stays in the coordinating conversation, a follow-up goes to the thread already working on the task, and independent tasks can run in parallel. Opening a task alongside the coordinator lets the user steer it directly. T3 runs this workflow with its own threads, environments and providers. [Claude Projects](https://code.claude.com/docs/en/claude-projects.md#send-work-and-read-results)
