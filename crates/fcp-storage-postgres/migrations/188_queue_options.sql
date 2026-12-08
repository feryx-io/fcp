-- What a queue does beyond its name, number, strategy and agents: the
-- fields a node's `[queue.queues.*]` always had and this table did not
-- (docs/CONFIGURATION_IN_DATABASE.md C9b), as one JSON object
-- (`fcp_core::QueueOptions`). `{}` is a queue as it always ran.
ALTER TABLE queue_configs ADD COLUMN IF NOT EXISTS options JSONB NOT NULL DEFAULT '{}';
