// Run via tests/loopback-dsh.mjs. Only the upstream in-memory FakeDsh is used.
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:dsh_app/remote/neko/bridge.dart';
import 'package:dsh_client/dsh_client.dart';
import 'package:neko_fixtures/fake_dsh.dart';

void check(bool condition, String message) {
  if (!condition) throw StateError(message);
}

Future<void> host() async {
  final fake = await FakeDsh.start();
  final decisions = <String>[];
  final prompts = <String>{};
  int uploads = 0, cancels = 0;
  fake.uploadFileBinary = (id, name, data) {
    check(
      id == 'sample' && name == 'note.txt' && utf8.decode(data) == 'sample',
      'unexpected upload',
    );
    uploads++;
    return {
      'ok': true,
      'value': {
        'receiptId': 'receipt',
        'file': {'attachmentId': 'note', 'name': name, 'bytes': data.length},
      },
    };
  };
  fake.handlers['session/prompt'] = (args) {
    final req = args['request'] as Map;
    final text = (req['content'] as List).first['text'] as String;
    check(
      req['sessionId'] == 'sample' && prompts.add(text),
      'unexpected or duplicate prompt',
    );
    if (text == 'allow' || text == 'reject') {
      final event = <String, Object?>{
        'type': 'waterfall',
        'event': 'approval/request',
        'eventId': text,
        'agentId': 'sample',
        'request': {'toolName': 'fixture'},
      };
      fake.pendingWaterfalls.add(event);
      if (text == 'reject') {
        // Re-deliver a pending approval on a fresh WebSocket generation.
        unawaited(fake.sockets.single.ws.close());
      } else {
        fake.sockets.single.event(event);
      }
    }
    return {'ok': true};
  };
  fake.handlers[r'$events/result'] = (args) {
    check(args['clientId'] == fake.sockets.last.clientId, 'stale generation');
    check(
      fake.pendingWaterfalls.single['eventId'] == args['eventId'],
      'wrong approval',
    );
    fake.pendingWaterfalls.clear();
    decisions.add((args['outcome'] as Map)['value'] as String);
    return {'ok': true};
  };
  fake.handlers['session/cancel'] = (args) {
    check((args['request'] as Map)['sessionId'] == 'sample', 'wrong cancel');
    cancels++;
    return {'ok': true};
  };
  stdout.writeln(fake.port);
  try {
    await stdin.first;
    check(
      uploads == 1 && cancels == 1 && prompts.join(',') == 'allow,reject,stop',
      'wrong counts',
    );
    check(decisions.join(',') == 'allowed-once,rejected', 'wrong decisions');
    check(fake.sockets.length == 2, 'wrong number of WebSockets');
    check(
      fake.requests.where((r) => r['path'] == '/').length == 1,
      'duplicate Host login',
    );
  } finally {
    await fake.close();
  }
}

Future<void> client() async {
  final c = await NekoBridge.fromEnvironment()!.connect();
  try {
    final receipt = await c.uploadFile(
      'sample',
      utf8.encode('sample'),
      name: 'note.txt',
    );
    check(receipt.receiptId == 'receipt', 'missing upload receipt');
    for (final id in ['allow', 'reject']) {
      final pending = c.hostEvents
          .where((e) => e is ApprovalRequestedEvent)
          .first;
      await c.prompt('sample', id);
      final event = await pending.timeout(
        const Duration(seconds: 12),
      ) as ApprovalRequestedEvent;
      check(event.request.eventId == id, 'unexpected event');
      await c.respondApproval(
        event.request,
        id == 'allow' ? ApprovalDecision.allowOnce : ApprovalDecision.reject,
      );
    }
    check(c.mux.generation?.number == 2, 'mux did not recover');
    await c.prompt('sample', 'stop');
    await c.cancel('sample');
  } finally {
    await c.close();
  }
}

Future<void> main(List<String> args) =>
    args.single == 'host' ? host() : client();
