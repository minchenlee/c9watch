-- OpenCode sample: schema is the DDL of the three tables as created by OpenCode; rows are sanitized.
CREATE TABLE `project` (
          `id` text PRIMARY KEY,
          `worktree` text NOT NULL,
          `vcs` text,
          `name` text,
          `icon_url` text,
          `icon_url_override` text,
          `icon_color` text,
          `time_created` integer NOT NULL,
          `time_updated` integer NOT NULL,
          `time_initialized` integer,
          `sandboxes` text NOT NULL,
          `commands` text
        , `time_active` integer DEFAULT 0 NOT NULL);
CREATE TABLE `session_v2` (
          `id` text PRIMARY KEY,
          `project_id` text NOT NULL,
          `workspace_id` text,
          `parent_id` text,
          `fork_session_id` text,
          `fork_boundary` text,
          `slug` text NOT NULL,
          `directory` text NOT NULL,
          `path` text,
          `title` text,
          `version` text NOT NULL,
          `share_url` text,
          `summary_additions` integer,
          `summary_deletions` integer,
          `summary_files` integer,
          `summary_diffs` text,
          `metadata` text,
          `cost` real DEFAULT 0 NOT NULL,
          `tokens_input` integer DEFAULT 0 NOT NULL,
          `tokens_output` integer DEFAULT 0 NOT NULL,
          `tokens_reasoning` integer DEFAULT 0 NOT NULL,
          `tokens_cache_read` integer DEFAULT 0 NOT NULL,
          `tokens_cache_write` integer DEFAULT 0 NOT NULL,
          `revert` text,
          `permission` text,
          `agent` text,
          `model` text,
          `time_created` integer NOT NULL,
          `time_updated` integer NOT NULL,
          `time_compacting` integer,
          `time_archived` integer,
          `time_suspended` integer, `resume_attempts` integer DEFAULT 0 NOT NULL, `time_idle` integer, `time_viewed` integer, `idle_outcome` text,
          CONSTRAINT `fk_session_v2_project_id_project_id_fk` FOREIGN KEY (`project_id`) REFERENCES `project`(`id`) ON DELETE CASCADE
        );
CREATE INDEX `session_v2_project_idx` ON `session_v2` (`project_id`);
CREATE INDEX `session_v2_workspace_idx` ON `session_v2` (`workspace_id`);
CREATE INDEX `session_v2_parent_idx` ON `session_v2` (`parent_id`);
CREATE INDEX `session_v2_time_suspended_idx` ON `session_v2` (`time_suspended`) WHERE "session_v2"."time_suspended" is not null;
CREATE TABLE IF NOT EXISTS "session_message" (
          `id` text PRIMARY KEY,
          `session_id` text NOT NULL,
          `type` text NOT NULL,
          `seq` integer NOT NULL,
          `time_created` integer NOT NULL,
          `time_updated` integer NOT NULL,
          `data` text NOT NULL,
          CONSTRAINT `fk_session_message_session_id_session_v2_id_fk` FOREIGN KEY (`session_id`) REFERENCES `session_v2`(`id`) ON DELETE CASCADE
        );
CREATE UNIQUE INDEX `session_message_session_seq_idx` ON `session_message` (`session_id`,`seq`);
CREATE INDEX `session_message_session_type_seq_idx` ON `session_message` (`session_id`,`type`,`seq`);
CREATE INDEX `session_message_session_time_created_id_idx` ON `session_message` (`session_id`,`time_created`,`id`);
CREATE INDEX `session_message_time_created_idx` ON `session_message` (`time_created`);

INSERT INTO project (id, worktree, vcs, time_created, time_updated, sandboxes, time_active) VALUES ('id-040001', '/Users/dev/project', 'git', 1767225600000, 1767225666495, '[]', 0);
INSERT INTO session_v2 (id, project_id, slug, directory, path, title, version, cost, tokens_input, tokens_output, tokens_reasoning, tokens_cache_read, tokens_cache_write, agent, model, time_created, time_updated, resume_attempts, time_idle, idle_outcome) VALUES ('ses_00040002', 'id-040001', 'redacted-slug', '/Users/dev/project', '', 'redacted title', '2.0.15', 0, 36441, 1803, 381, 283860, 0, 'build', '{"id":"space-bunny-free","providerID":"opencode","variant":"high"}', 1767225600000, 1767225666495, 0, 1767225720126, 'succeeded');
INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) VALUES ('msg_00040003', 'ses_00040002', 'user', 4, 1767225600102, 1767225600104, '{"time":{"created":1767225600102},"text":"redacted text 1"}');
INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) VALUES ('msg_00040004', 'ses_00040002', 'assistant', 5, 1767225600173, 1767225600969, '{"time":{"created":1767225600173,"completed":1767225600960},"agent":"build","model":{"id":"~deepseek/deepseek-flash-latest","providerID":"openrouter","variant":"high"},"finish":"error","error":{"type":"redacted-error","message":"redacted","status":402},"content":[]}');
INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) VALUES ('msg_00040005', 'ses_00040002', 'idle', 7, 1767225600974, 1767225600978, '{"time":{"created":1767225600974},"outcome":"failed"}');
INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) VALUES ('msg_00040006', 'ses_00040002', 'model-switched', 9, 1767225665110, 1767225665119, '{"time":{"created":1767225665110},"model":{"id":"space-bunny-free","providerID":"opencode","variant":"high"},"previous":{"id":"~deepseek/deepseek-flash-latest","providerID":"openrouter","variant":"high"}}');
INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) VALUES ('msg_00040007', 'ses_00040002', 'user', 12, 1767225665164, 1767225665165, '{"time":{"created":1767225665164},"text":"redacted text 2"}');
INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) VALUES ('msg_00040008', 'ses_00040002', 'assistant', 15, 1767225665215, 1767225669331, '{"time":{"created":1767225665215,"completed":1767225669331,"streamed":1767225669089},"agent":"build","model":{"id":"space-bunny-free","providerID":"opencode","variant":"high"},"finish":"tool-calls","cost":0,"tokens":{"input":14176,"output":93,"reasoning":57,"cache":{"read":142,"write":0}},"content":[{"type":"reasoning","text":"redacted thinking","time":{"created":1767225667023,"completed":1767225669061}},{"type":"text","text":"redacted text 3"},{"type":"tool","id":"call_00040009","name":"shell","executed":false,"state":{"status":"completed","input":{"command":"redacted-command-1"},"content":[{"type":"text","text":"redacted output"}],"metadata":{"status":"completed","truncated":false,"exit":0}},"time":{"created":1767225668908,"completed":1767225669160,"ran":1767225669075}},{"type":"tool","id":"call_00040010","name":"shell","executed":false,"state":{"status":"completed","input":{"command":"redacted-command-2"},"content":[{"type":"text","text":"redacted output"}],"metadata":{"status":"completed","truncated":false,"exit":0}},"time":{"created":1767225668915,"completed":1767225669328,"ran":1767225669085}}]}');
INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) VALUES ('msg_00040011', 'ses_00040002', 'assistant', 30, 1767225669350, 1767225677474, '{"time":{"created":1767225669350,"completed":1767225677473,"streamed":1767225673666},"agent":"build","model":{"id":"space-bunny-free","providerID":"opencode","variant":"high"},"finish":"tool-calls","cost":0,"tokens":{"input":14939,"output":248,"reasoning":91,"cache":{"read":14318,"write":0}},"content":[{"type":"reasoning","text":"redacted thinking","time":{"created":1767225671545,"completed":1767225673646}},{"type":"tool","id":"call_00040012","name":"shell","executed":false,"state":{"status":"completed","input":{"command":"redacted-command-3"},"content":[{"type":"text","text":"redacted output"}],"metadata":{"status":"completed","truncated":false,"exit":0}},"time":{"created":1767225673627,"completed":1767225673880,"ran":1767225673653}},{"type":"tool","id":"call_00040013","name":"shell","executed":false,"state":{"status":"completed","input":{"command":"redacted-command-4"},"content":[{"type":"text","text":"redacted output"}],"metadata":{"status":"completed","truncated":false,"exit":0}},"time":{"created":1767225673637,"completed":1767225677468,"ran":1767225673663}}]}');
INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) VALUES ('msg_00040014', 'ses_00040002', 'assistant', 43, 1767225677491, 1767225682770, '{"time":{"created":1767225677491,"completed":1767225682770,"streamed":1767225681325},"agent":"build","model":{"id":"space-bunny-free","providerID":"opencode","variant":"high"},"finish":"tool-calls","cost":0,"tokens":{"input":2660,"output":218,"reasoning":76,"cache":{"read":29257,"write":0}},"content":[{"type":"reasoning","text":"redacted thinking","time":{"created":1767225678934,"completed":1767225681302}},{"type":"tool","id":"call_00040015","name":"shell","executed":false,"state":{"status":"completed","input":{"command":"redacted-command-5"},"content":[{"type":"text","text":"redacted output"}],"metadata":{"status":"completed","truncated":false,"exit":0}},"time":{"created":1767225681155,"completed":1767225682766,"ran":1767225681308}},{"type":"tool","id":"call_00040016","name":"shell","executed":false,"state":{"status":"completed","input":{"command":"redacted-command-6"},"content":[{"type":"text","text":"redacted output"}],"metadata":{"status":"completed","truncated":false,"exit":0}},"time":{"created":1767225681165,"completed":1767225681440,"ran":1767225681318}}]}');
INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) VALUES ('msg_00040017', 'ses_00040002', 'assistant', 56, 1767225682793, 1767225685198, '{"time":{"created":1767225682793,"completed":1767225685197,"streamed":1767225685172},"agent":"build","model":{"id":"space-bunny-free","providerID":"opencode","variant":"high"},"finish":"tool-calls","cost":0,"tokens":{"input":1936,"output":81,"reasoning":24,"cache":{"read":31917,"write":0}},"content":[{"type":"reasoning","text":"redacted thinking","time":{"created":1767225684463,"completed":1767225685158}},{"type":"tool","id":"call_00040018","name":"shell","executed":false,"state":{"status":"completed","input":{"command":"redacted-command-7"},"content":[{"type":"text","text":"redacted output"}],"metadata":{"status":"completed","truncated":false,"exit":1}},"time":{"created":1767225684966,"completed":1767225685196,"ran":1767225685166}}]}');
INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) VALUES ('msg_00040019', 'ses_00040002', 'assistant', 65, 1767225685212, 1767225692481, '{"time":{"created":1767225685212,"completed":1767225692481,"streamed":1767225688835},"agent":"build","model":{"id":"space-bunny-free","providerID":"opencode","variant":"high"},"finish":"tool-calls","cost":0,"tokens":{"input":127,"output":69,"reasoning":0,"cache":{"read":33853,"write":0}},"content":[{"type":"tool","id":"call_00040020","name":"shell","executed":false,"state":{"status":"completed","input":{"command":"redacted-command-8"},"content":[{"type":"text","text":"redacted output"}],"metadata":{"status":"completed","truncated":false,"exit":0}},"time":{"created":1767225688444,"completed":1767225692473,"ran":1767225688832}}]}');
INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) VALUES ('msg_00040021', 'ses_00040002', 'assistant', 72, 1767225692510, 1767225694901, '{"time":{"created":1767225692510,"completed":1767225694900,"streamed":1767225694764},"agent":"build","model":{"id":"space-bunny-free","providerID":"opencode","variant":"high"},"finish":"tool-calls","cost":0,"tokens":{"input":464,"output":137,"reasoning":33,"cache":{"read":33980,"write":0}},"content":[{"type":"reasoning","text":"redacted thinking","time":{"created":1767225693678,"completed":1767225694754}},{"type":"tool","id":"call_00040022","name":"shell","executed":false,"state":{"status":"completed","input":{"command":"redacted-command-9"},"content":[{"type":"text","text":"redacted output"},{"type":"text","text":"redacted output"}],"metadata":{"status":"completed","truncated":false,"exit":1}},"time":{"created":1767225694607,"completed":1767225694897,"ran":1767225694760}}]}');
INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) VALUES ('msg_00040023', 'ses_00040002', 'assistant', 81, 1767225694951, 1767225698399, '{"time":{"created":1767225694951,"completed":1767225698399,"streamed":1767225698298},"agent":"build","model":{"id":"space-bunny-free","providerID":"opencode","variant":"high"},"finish":"tool-calls","cost":0,"tokens":{"input":361,"output":102,"reasoning":34,"cache":{"read":34444,"write":0}},"content":[{"type":"reasoning","text":"redacted thinking","time":{"created":1767225697491,"completed":1767225698284}},{"type":"tool","id":"call_00040024","name":"shell","executed":false,"state":{"status":"completed","input":{"command":"redacted-command-10"},"content":[{"type":"text","text":"redacted output"}],"metadata":{"status":"completed","truncated":false,"exit":0}},"time":{"created":1767225698266,"completed":1767225698398,"ran":1767225698291}}]}');
INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) VALUES ('msg_00040025', 'ses_00040002', 'assistant', 90, 1767225698415, 1767225707210, '{"time":{"created":1767225698415,"completed":1767225707209,"streamed":1767225702027},"agent":"build","model":{"id":"space-bunny-free","providerID":"opencode","variant":"high"},"finish":"tool-calls","cost":0,"tokens":{"input":491,"output":87,"reasoning":51,"cache":{"read":34805,"write":0}},"content":[{"type":"reasoning","text":"redacted thinking","time":{"created":1767225700260,"completed":1767225702002}},{"type":"tool","id":"call_00040026","name":"shell","executed":false,"state":{"status":"completed","input":{"command":"redacted-command-11"},"content":[{"type":"text","text":"redacted output"}],"metadata":{"status":"completed","truncated":false,"exit":0}},"time":{"created":1767225701825,"completed":1767225707190,"ran":1767225702014}}]}');
INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) VALUES ('msg_00040027', 'ses_00040002', 'assistant', 99, 1767225707269, 1767225708864, '{"time":{"created":1767225707269,"completed":1767225708863,"streamed":1767225708833},"agent":"build","model":{"id":"space-bunny-free","providerID":"opencode","variant":"high"},"finish":"tool-calls","cost":0,"tokens":{"input":422,"output":46,"reasoning":0,"cache":{"read":35296,"write":0}},"content":[{"type":"tool","id":"call_00040028","name":"shell","executed":false,"state":{"status":"completed","input":{"command":"redacted-command-12"},"content":[{"type":"text","text":"redacted output"}],"metadata":{"status":"completed","truncated":false,"exit":0}},"time":{"created":1767225708782,"completed":1767225708861,"ran":1767225708828}}]}');
INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) VALUES ('msg_00040029', 'ses_00040002', 'assistant', 106, 1767225708886, 1767225720117, '{"time":{"created":1767225708886,"completed":1767225720111,"streamed":1767225720106},"agent":"build","model":{"id":"space-bunny-free","providerID":"opencode","variant":"high"},"finish":"stop","cost":0,"tokens":{"input":334,"output":714,"reasoning":15,"cache":{"read":35718,"write":0}},"content":[{"type":"reasoning","text":"redacted thinking","time":{"created":1767225710757,"completed":1767225720092}},{"type":"text","text":"redacted text 4"}]}');
INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) VALUES ('msg_00040030', 'ses_00040002', 'idle', 113, 1767225720126, 1767225720127, '{"time":{"created":1767225720126},"outcome":"succeeded"}');
