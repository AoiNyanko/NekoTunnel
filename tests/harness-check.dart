import 'dart:async';
import 'dart:io';

import 'package:dsh_app/remote/neko/bridge.dart';
import 'package:dsh_client/dsh_client.dart';

Future<void> main(List<String> args) async {
  final c = await NekoBridge.fromEnvironment()!.connect();
  try {
    final models = await c.listModels();
    print(
      'providers ${models.routableProviders}, errors=${models.failures.map((e) => e.provider).toList()}',
    );
    final preset = await c.permissionPresets();
    print(
      'permissions ${preset.options.map((e) => e.value).toList()} default=${preset.defaultPreset}',
    );
    final list = await c.listSessions();
    print(
      'sessions=${list.length}, in sample=${list.where((s) => s.cwd == "/work").length}',
    );
    if (args.isEmpty) return;
    if (args.single == 'workspace') {
      final result = await c.createWorkspace('/work');
      print('workspace ready, created: ${result.created}');
      return;
    }
    if (args.single == 'choose') {
      final session = await c.createSession(cwd: '/work');
      await c.renameSession(session.sessionId, 'NekoTunnel sample');
      print('created');
      return;
    }
    final s = list.firstWhere((e) => e.cwd == '/work');
    final snap = await c
        .watch(s.sessionId)
        .where((e) => e is SessionSnapshotEvent)
        .cast<SessionSnapshotEvent>()
        .first
        .timeout(const Duration(seconds: 20));
    print(
      'active=${s.running} events ${snap.events.map((e) => e.runtimeType).toList()}',
    );
    for (final event in snap.events) {
      if (event is TurnEndedEvent) print('turn: ${event.reason.kind}');
    }
  } finally {
    await c.close();
  }
}
