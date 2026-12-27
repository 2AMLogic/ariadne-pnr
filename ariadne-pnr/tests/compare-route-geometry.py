"""Compare KLayout's direct DEF import with the route-only GDS from Ariadne."""

import json
from pathlib import Path

import pya

options = pya.LoadLayoutOptions()
config = options.lefdef_config
config.lef_files = [str(Path(name).resolve()) for name in ("technology.lef", "macros.lef")]
for purpose in (
    "blockages", "cell_outlines", "fills", "labels", "lef_labels", "lef_pins",
    "obstructions", "pins", "placement_blockages", "regions",
):
    setattr(config, "produce_" + purpose, False)
config.routing_suffix = config.special_routing_suffix = config.via_geometry_suffix = ""
options.lefdef_config = config

direct = pya.Layout()
direct.read("routed.def", options)
stream = pya.Layout()
stream.read("routed.gds")
assert direct.dbu == stream.dbu
by_name = {direct.get_info(i).name: i for i in direct.layer_indexes()}
for name, (layer, datatype) in json.loads(Path("layer_map.json").read_text()).items():
    expected = pya.Region(direct.top_cell().begin_shapes_rec(by_name[name]))
    drawn = pya.Region(stream.top_cell().begin_shapes_rec(stream.find_layer(layer, datatype)))
    difference = expected ^ drawn
    assert difference.is_empty(), f"{name} differs over {difference.bbox()}"
print("DEF and GDS route geometry agree")
