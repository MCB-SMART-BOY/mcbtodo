-- Initial rows from a v0.10.1 workspace created with the name 'previous release'.
-- Keep its exact UUIDs, request hash, receipt, changes and decision seal.
PRAGMA foreign_keys = OFF;
DROP TABLE citations;
DELETE FROM changes;
DELETE FROM commits;
DELETE FROM grants;
DELETE FROM local_binding;
DELETE FROM objects;
DELETE FROM receipts;
DELETE FROM scopes;
DELETE FROM users;
DELETE FROM vault;
INSERT INTO changes VALUES(
    0,
    CAST('[{"scope":{"id":"d31a782b-d9aa-42b3-b677-99f52805b024","home":null,"rev":1,"name":"previous release","project":null}},{"user":{"id":"fd521758-26fe-4c80-b9a7-440b1d87e0df","name":"owner"}}]' AS BLOB)
);
INSERT INTO commits VALUES(
    0,
    X'dcb0e71d1217401f8f7875eaa91e6e6c',
    '',
    'bd424f86c9ca9879602f4290888956c9dddd4b521eba5ffa95c1410873a9a4a8'
);
INSERT INTO grants VALUES(
    X'dca83c1e66d25a2f9871a2c78c956c2e',
    X'fd52175826fe4c80b9a7440b1d87e0df',
    X'fd52175826fe4c80b9a7440b1d87e0df',
    NULL,
    X'd31a782bd9aa42b3b67799f52805b024',
    '["manage"]',
    NULL,
    0
);
INSERT INTO local_binding VALUES(
    1,
    X'fd52175826fe4c80b9a7440b1d87e0df'
);
INSERT INTO objects VALUES(
    X'd31a782bd9aa42b3b67799f52805b024',
    'scope',
    NULL,
    1
);
INSERT INTO receipts VALUES(
    1,
    X'00000000000000000000000000000000',
    '76e49b90461fc859643eea2b9bbdf36187abc224a50e385336f552f415cadc1b',
    0,
    X'dcb0e71d1217401f8f7875eaa91e6e6c',
    CAST('{"actor":null,"request_id":"00000000-0000-0000-0000-000000000000","commit":"dcb0e71d-1217-401f-8f78-75eaa91e6e6c","cursor":{"root":"d31a782b-d9aa-42b3-b677-99f52805b024","epoch":"ea9f74a6-e61c-4652-8d77-c7d955fef582","seq":0,"digest":"bd424f86c9ca9879602f4290888956c9dddd4b521eba5ffa95c1410873a9a4a8"},"created":["d31a782b-d9aa-42b3-b677-99f52805b024","fd521758-26fe-4c80-b9a7-440b1d87e0df"],"completed":[],"unlocked":[],"reopened":[],"events":[]}' AS BLOB)
);
INSERT INTO scopes VALUES(
    X'd31a782bd9aa42b3b67799f52805b024',
    'previous release',
    0,
    NULL,
    NULL,
    NULL
);
INSERT INTO users VALUES(
    X'fd52175826fe4c80b9a7440b1d87e0df',
    'owner'
);
INSERT INTO vault VALUES(
    1,
    X'd31a782bd9aa42b3b67799f52805b024',
    X'ea9f74a6e61c46528d77c7d955fef582',
    '85e24a9e771f0e1c21cc7158097dd2372143e3e63a9946b367c2dc97c1104fdb',
    0,
    'bd424f86c9ca9879602f4290888956c9dddd4b521eba5ffa95c1410873a9a4a8',
    'ee828f509298705a492287011c518b221bb1780d6d0c0d0037b5ff5c99b015e8'
);
