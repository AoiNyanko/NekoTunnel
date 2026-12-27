// Opt-in read-only check against a dedicated fixture. Never send a prompt,
// create a terminal or print message content. Use the dsh-Go app package config.
import 'dart:io';

import 'package:dsh_app/remote/neko/neko_ffi.dart';
import 'package:dsh_app/remote/neko/neko_server.dart';
import 'package:dsh_client/dsh_client.dart';

Future<void> main(List<String> args) async {
  if (args.length != 7) {
    throw ArgumentError(
      'Expected identity file, server file, peer, session, cwd, terminal and fixture marker',
    );
  }
  final [identity, config, peer, sessionId, cwd, terminalId, marker] = args;
  final server = NekoServer.decode(File(config).readAsStringSync());
  final password = stdin.readLineSync();
  if (password == null || password.isEmpty || marker.isEmpty)
    throw ArgumentError('Missing fixture input');
  final bridge = await NekoFfi.connectBridge(
    identityPath: identity,
    server: server.host,
    relay: server.relay,
    key: server.key,
    peer: peer,
    route: 'relay',
    password: password,
  );
  final connection = DshConnection(
    bridge.base,
    httpClientFactory: bridge.makeClient,
  );
  DshClient? client;
  try {
    client = await DshClient.connectCarrier(DshHttpCarrier(connection));
    final rows = await client.listSessions();
    final row = rows.singleWhere((s) => s.sessionId == sessionId);
    if (row.cwd != cwd) throw StateError('Unexpected workspace');
    final snap = await client
        .watch(sessionId)
        .where((e) => e is SessionSnapshotEvent)
        .cast<SessionSnapshotEvent>()
        .first
        .timeout(const Duration(seconds: 20));
    if (!snap.events.whereType<AssistantMessageEvent>().any(
      (e) => e.message.text.contains(marker),
    )) {
      throw StateError('Missing fixture in pre-existing session');
    }
    final terminals = await client.listTerminals(sessionId);
    if (!terminals.any((t) => t.id == terminalId))
      throw StateError('Expected terminal unavailable');
    if (!NekoFfi.isAlive(bridge.handle))
      throw StateError('Disconnected during verification');
    stdout.writeln(
      'PASS dsh-Go FFI ${bridge.path}, matching workspace, history, session and terminal',
    );
  } finally {
    await client?.close();
    connection.close(force: true);
    NekoFfi.closeBridge(bridge.handle);
  }
}
