import 'package:flutter/services.dart';

/// Linux-only opt-in prototype. Pixel ownership transfers only on success.
class NativeTexture {
  NativeTexture(this.id);
  static const channel = MethodChannel('foss_rdp/native_texture');
  final int id;
  static Future<int> activeCount() async => (await channel.invokeMethod<int>('active'))!;
  static Future<Map<String, dynamic>> resources() async =>
      Map<String, dynamic>.from((await channel.invokeMapMethod<String, dynamic>('resources'))!);
  static Future<NativeTexture> create({bool reuseStorage = false}) async =>
      NativeTexture((await channel.invokeMethod<int>('create', {'reuse_storage': reuseStorage}))!);
  Future<void> present(int frame) =>
      channel.invokeMethod<void>('present', {'id': id, 'frame': frame});
  Future<Map<String, dynamic>> stats() async =>
      Map<String, dynamic>.from((await channel.invokeMapMethod<String, dynamic>(
        'stats', {'id': id}))!);
  Future<void> dispose() => channel.invokeMethod<void>('dispose', {'id': id});
}
