// Against tests/approval-fixture.mjs only. Two independent Rust sessions.
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:dsh_app/remote/neko/bridge.dart';
import 'package:dsh_client/dsh_client.dart';

void check(bool ok, String message) {
  if (!ok) throw StateError(message);
}

Future<DshClient> observer() {
  final v = jsonDecode(Platform.environment['NEKO_OBSERVER']!);
  final uri = Uri.parse(v['origin'] as String);
  check(uri.host == '127.0.0.1' && uri.scheme == 'http', 'unexpected bridge');
  return DshClient.connectCarrier(
    DshHttpCarrier(
      DshConnection(
        uri,
        cookie: DshCookie(
          name: v['name'],
          value: v['secret'],
          authority: uri.authority,
        ),
      ),
    ),
  );
}

Future<void> main(List<String> args) async {
  check(
    Platform.environment['NEKO_SANDBOX_TASK'] == 'approvals',
    'requires isolated fixture',
  );
  final a = await NekoBridge.fromEnvironment()!.connect();
  final b = await observer();
  try {
    await a.createWorkspace('/work');
    for (final mode in args) {
      final id = (await a.createSession(cwd: '/work')).sessionId;
      await a.setPermissionPreset(id, 'read-only');
      final ready = Completer<void>();
      final finish = Completer<TurnEndedEvent>();
      final streaming = Completer<void>();
      var tools = 0, ok = 0, decisions = 0, denied = 0;
      final sub = a.watch(id).listen((event) {
        if (event is SessionSnapshotEvent && !ready.isCompleted)
          ready.complete();
        if (event is AssistantChunkEvent && !streaming.isCompleted)
          streaming.complete();
        if (event is ToolCallEvent) tools++;
        if (event is ToolResultEvent && !event.isSurfaceReplacement) {
          if (event.isError) denied++;
          if (!event.isError &&
              jsonEncode(event.data).contains('neko-approval-ok'))
            ok++;
        }
        if (event is ApprovalDecidedEvent) decisions++;
        if (event is TurnEndedEvent && !finish.isCompleted)
          finish.complete(event);
      });
      try {
        await ready.future.timeout(const Duration(seconds: 10));
        await a.prompt(id, mode == 'cancel' ? 'NT_STOP' : 'NT_APPROVAL');
        if (mode == 'cancel') {
          await streaming.future.timeout(const Duration(seconds: 12));
          await b.cancel(id);
        } else {
          ApprovalRequest? request(DshClient c) => c.mux.pendingRequests
              .whereType<ApprovalRequestedEvent>()
              .where((e) => e.request.sessionId == id)
              .firstOrNull
              ?.request;
          for (var i = 0; i < 100 && !finish.isCompleted; i++) {
            if (request(a) != null && request(b) != null) break;
            await Future<void>.delayed(const Duration(milliseconds: 100));
          }
          final ra = request(a), rb = request(b);
          print(
            'approval peers: ${ra != null}/${rb != null}, calls: $tools, decisions: $decisions, errors: $denied',
          );
          if (ra == null || rb == null || ra.eventId != rb.eventId) {
            if (!finish.isCompleted) await a.cancel(id);
            throw StateError('missing shared approval');
          }
          if (mode == 'recover') {
            final gen = b.mux.generation!.number;
            print('DROP observer');
            for (var i = 0; i < 200; i++) {
              if ((b.mux.generation?.number ?? 0) > gen && request(b) != null)
                break;
              await Future<void>.delayed(const Duration(milliseconds: 100));
            }
            check(
              (b.mux.generation?.number ?? 0) > gen &&
                  request(b)?.eventId == ra.eventId,
              'missing redelivery',
            );
            await b.respondApproval(request(b)!, ApprovalDecision.allowOnce);
          } else if (mode == 'race') {
            await Future.wait([
              a.respondApproval(ra, ApprovalDecision.allowOnce),
              b.respondApproval(rb, ApprovalDecision.allowOnce),
            ]);
          } else {
            await b.respondApproval(
              rb,
              mode == 'allow'
                  ? ApprovalDecision.allowOnce
                  : ApprovalDecision.reject,
            );
          }
        }
        final end = await finish.future.timeout(const Duration(seconds: 20));
        print(
          '$mode: ${end.reason.kind} call=$tools ok=$ok denied=$denied decisions=$decisions',
        );
        if (mode == 'cancel') {
          check(
            end.reason.kind == 'aborted' && tools == 0,
            'cancel did not abort',
          );
        } else {
          check(
            end.reason.kind == 'completed' && tools == 1 && decisions == 1,
            'unexpected turn',
          );
          check(
            mode == 'reject' ? ok == 0 && denied == 1 : ok == 1 && denied == 0,
            'unexpected tool result',
          );
        }
      } finally {
        await sub.cancel();
      }
    }
  } finally {
    await b.close();
    await a.close();
  }
}
