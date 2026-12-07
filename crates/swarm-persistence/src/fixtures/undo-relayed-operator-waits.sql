-- Test-only: an outside wait recorded before schema 244 whose party is the
-- operator under another name, on the current block of a blocked task. Rows
-- are created here so the step can be undone on an empty database too;
-- existing ones are kept.
INSERT OR IGNORE INTO operators (id, display_name)
VALUES ('00000000-0000-7000-8000-000000000244', 'Relayed wait fixture operator');
INSERT OR IGNORE INTO hives (id, name, operator_id)
VALUES ('00000000-0000-7000-8000-000000000245', 'Relayed wait fixture Hive',
        '00000000-0000-7000-8000-000000000244');
INSERT OR IGNORE INTO tasks (id, title, workspace, state, hive_id)
VALUES ('00000000-0000-7000-8000-000000000246', 'Relayed wait fixture task',
        '/workspace/relayed-fixture', 'blocked', '00000000-0000-7000-8000-000000000245');
INSERT OR IGNORE INTO task_activity (sequence, task_id, kind, to_state, note, actor_kind)
VALUES (2440000, '00000000-0000-7000-8000-000000000246', 'state_changed', 'blocked',
        'Waiting on: A tester, through the operator' || char(10)
            || 'Needs: the tester''s answer on the build' || char(10)
            || 'Recheck: 2026-10-20T13:00:00Z',
        'worker');
INSERT OR IGNORE INTO task_waits
    (task_id, block_sequence, kind, needs, party, resume_at, created_at, actor_kind)
VALUES ('00000000-0000-7000-8000-000000000246', 2440000, 'outside',
        'the tester''s answer on the build', 'A tester, through the operator',
        1792501200, 1, 'worker');
