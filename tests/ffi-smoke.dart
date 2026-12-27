import 'dart:convert';
import 'dart:ffi';
import 'dart:io';

import 'package:ffi/ffi.dart';

typedef _StrFn = Pointer<Utf8> Function(Pointer<Utf8>);
typedef _AliveNative = Int32 Function(Uint64);
typedef _AliveDart = int Function(int);
typedef _CloseNative = Void Function(Uint64);
typedef _CloseDart = void Function(int);
typedef _FreeNative = Void Function(Pointer<Utf8>);
typedef _FreeDart = void Function(Pointer<Utf8>);

void main(List<String> args) async {
  if (args.isEmpty) {
    stderr.writeln('Usage: dart run ffi-smoke.dart <dll_path> [connect_json_path]');
    exit(2);
  }
  final lib = DynamicLibrary.open(args[0]);
  final ensureId = lib.lookupFunction<_StrFn, _StrFn>('neko_ensure_identity');
  final connectBridge = lib.lookupFunction<_StrFn, _StrFn>('neko_connect_bridge');
  final bridgeAlive = lib.lookupFunction<_AliveNative, _AliveDart>('neko_bridge_alive');
  final bridgeClose = lib.lookupFunction<_CloseNative, _CloseDart>('neko_bridge_close');
  final stringFree = lib.lookupFunction<_FreeNative, _FreeDart>('neko_string_free');

  String callJson(_StrFn fn, String input) {
    final p = input.toNativeUtf8();
    try {
      final out = fn(p);
      try {
        return out.toDartString();
      } finally {
        stringFree(out);
      }
    } finally {
      calloc.free(p);
    }
  }

  final tmp = await Directory.systemTemp.createTemp('neko-ffi-test-');
  try {
    final idPath = '${tmp.path}${Platform.pathSeparator}id.json';
    final idRes = jsonDecode(callJson(ensureId, idPath)) as Map<String, dynamic>;
    if (idRes['ok'] != true) {
      throw StateError('ensureIdentity failed: $idRes');
    }
    stdout.writeln('IDENTITY_OK id=${idRes['id']} pub=${idRes['public']}');
    if (bridgeAlive(99999) != 0) {
      throw StateError('expected invalid handle to be dead');
    }
    if (args.length >= 2) {
      final params = await File(args[1]).readAsString();
      final connRes = jsonDecode(callJson(connectBridge, params)) as Map<String, dynamic>;
      if (connRes['ok'] != true) {
        throw StateError('connectBridge failed: $connRes');
      }
      final handle = (connRes['handle'] as num).toInt();
      final port = (connRes['port'] as num).toInt();
      final path = connRes['path'] as String;
      stdout.writeln('BRIDGE_OK handle=$handle port=$port path=$path');
      if (bridgeAlive(handle) != 1) {
        throw StateError('expected live handle');
      }
      final sock = await Socket.connect('127.0.0.1', port, timeout: const Duration(seconds: 5));
      final token = connRes['token'] as String;
      sock.add([for (var i=0;i<token.length;i+=2) int.parse(token.substring(i,i+2),radix:16)]);
      sock.write('hello-ffi-bridge\n');
      await sock.flush();
      final data = await sock.first.timeout(const Duration(seconds: 5));
      final text = utf8.decode(data);
      await sock.close();
      if (!text.contains('hello-ffi-bridge')) {
        throw StateError('unexpected echo reply: $text');
      }
      stdout.writeln('ECHO_OK reply=${text.trim()}');
      bridgeClose(handle);
      if (bridgeAlive(handle) != 0) {
        throw StateError('expected closed handle to be dead');
      }
      stdout.writeln('CLOSE_OK');
    }
  } finally {
    await tmp.delete(recursive: true);
  }
}
