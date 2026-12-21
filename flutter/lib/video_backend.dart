const nativeTextureBuildDefault = bool.fromEnvironment(
  'FOSS_RDP_NATIVE_TEXTURE',
  defaultValue: true,
);

/// Selects the Linux renderer, with a portable escape hatch.
/// Explicit widget overrides are reserved for test/diagnostic callers.
bool useLinuxNativeTexture({
  required bool isLinux,
  required bool? override,
  required String? environment,
  required bool buildDefault,
}) {
  if (!isLinux) return false;
  if (override != null) return override;
  return switch (environment) {
    'rgba' => false,
    'texture' => true,
    _ => buildDefault,
  };
}
