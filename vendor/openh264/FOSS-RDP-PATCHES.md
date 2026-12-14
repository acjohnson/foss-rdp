# Provenance and narrow patch

Rust wrapper sources and README copied unchanged before patching from
ralfbiedert/openh264-rs v0.9.10, commit
8c6f1ccd38525d00afe9321c0c5cd90576f14cba (BSD-2-Clause, Ralf Biedert).
Upstream's README identifies that license; the tag carries no separate wrapper
LICENSE file. Cargo metadata is normalized to standalone dependencies; test,
example and media assets are omitted. The bundled native codec is **not**
vendored or modified: registry openh264-sys2 0.9.10 stays locked as before.

Local change: `EncoderConfig::fixed_slice_count(NonZeroU16)` exposes OpenH264's
SM_FIXEDSLCNUM_SLICE/uiSliceNum at the normal initial/dimension-change config
site. Last slice-setting setter wins; default None preserves single-slice
behavior. No unsafe raw-pointer reconfiguration is added to application code.
Remove this patch once an equivalent upstream API is available and validated.

Native upstream encoder_ext.cpp InitSliceSettings caps effective thread count
at min(requested threads, maximum slices). With multiple workers it disables
loop filtering across slice boundaries; this may change quality/bytes. Requested
counts are not proof of actual parallel execution; the audit also records VCL
NAL counts and process CPU across all workers.

`YUVBuffer::write_rgb8_rows` exposes the existing RGB8 optimizer for an even
band of rows. The server can now filter into small RGB bands and convert directly
into reusable, full-frame I420 planes without a full resized RGB intermediate.
