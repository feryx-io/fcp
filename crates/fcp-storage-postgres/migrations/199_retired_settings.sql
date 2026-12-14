-- Settings retired in v0.25.811 (docs/SETTINGS_AUDIT.md U5): the keys no
-- binary read are deleted from the catalog, and a file that sets one is
-- refused at startup. Of them, only the media server's AF_XDP keys and its
-- replica lag were ever settings the store could hold (the rest were
-- marked never read, which the store refused); their rows go. A node
-- reads only the keys its catalog has, so an older media server during a
-- rolling upgrade loses nothing it used: the AF_XDP path was compiled out,
-- and the lag applied to a replica it never read from.
--
-- Rows only: no table, column or type changes.

DELETE FROM settings
WHERE service = 'media'
  AND key IN (
      'media.xdp_enabled',
      'media.xdp_interface',
      'media.xdp_mode',
      'storage.max_replica_lag_secs'
  );

DELETE FROM settings_conflicts
WHERE service = 'media'
  AND key IN (
      'media.xdp_enabled',
      'media.xdp_interface',
      'media.xdp_mode',
      'storage.max_replica_lag_secs'
  );
