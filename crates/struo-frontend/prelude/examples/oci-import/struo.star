oci_import(
    name = "base",
    archive = "base.oci.tar",
)

oci_load(
    name = "base_load",
    dependencies = {"image": ["base"]},
)
