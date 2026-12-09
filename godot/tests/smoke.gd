extends SceneTree

var _failed: bool = false


func _check(condition: bool, label: String) -> bool:
	if not condition:
		_failed = true
		push_error("Contract assertion failed: %s" % label)
	return condition


func _initialize() -> void:
	if not _check(ClassDB.class_exists("RustConveyorNetwork"), "RustConveyorNetwork registered"):
		quit(1)
		return
	var network: Object = ClassDB.instantiate("RustConveyorNetwork")
	for method_name: String in [
		"item_entry_route", "set_identity_limit", "upload_multimesh",
		"add_path", "add_path_gaps", "split_before", "join_paths",
		"piece_location", "piece_at", "locate_on_path",
		"configure_fixed", "insert_item_at", "insert_item_on_piece",
		"extract_item", "extract_items_in_range", "extract_items_on_piece",
		"item_tag", "insert_item_at_with_tag", "insert_item_on_piece_with_tag",
		"set_producer_with_tag", "set_split_round_robin", "set_split_priority",
		"set_split_filter", "set_split_ratio",
		"set_segment_speed", "set_segment_step_units", "segment_step_units",
	]:
		if not _check(network.has_method(method_name), "method %s exists" % method_name):
			quit(1)
			return
	_test_multimesh_upload(network)
	_test_identity_limit()
	_test_manifest_and_provenance()
	_test_weighted_paths()
	_test_mid_belt_exchange()
	_test_split_routing_and_tags()
	_test_tiered_belts()
	if _failed:
		quit(1)
		return
	var result: Dictionary = network.call("configure", 1.0, 1.0 / 60.0, 0.25)
	_check(result.get("ok", false), "configure")
	result = network.call(
		"add_segment", 1, sqrt(0.5), PackedInt64Array([41]), PackedFloat64Array([0.0]), 1, 1
	)
	_check(result.get("ok", false), "add_segment")
	for index: int in range(30):
		result = network.call("tick", PackedInt64Array(), PackedInt64Array())
		_check(result.get("ok", false), "tick %d" % index)
	var sample: Dictionary = network.call(
		"sample_ranges", PackedInt64Array([1]), PackedFloat64Array([0.0]),
		PackedFloat64Array([sqrt(0.5)]), 100
	)
	_check(sample.get("ok", false), "sample_ranges")
	var ids: PackedInt64Array = sample["ids"]
	var positions: PackedFloat64Array = sample["positions"]
	_check(ids == PackedInt64Array([41]), "sampled id 41")
	_check(absf(positions[0] - 0.5) < 0.00000001, "sampled position 0.5")
	var snapshot: PackedByteArray = network.call("snapshot")
	var restored: Object = ClassDB.instantiate("RustConveyorNetwork")
	result = restored.call("restore", snapshot)
	_check(result.get("ok", false), "restore valid snapshot")
	var corrupt: PackedByteArray = snapshot.slice(0, snapshot.size() - 1)
	result = restored.call("restore", corrupt)
	_check(not result.get("ok", true), "reject corrupt snapshot")
	sample = restored.call(
		"sample_ranges", PackedInt64Array([1]), PackedFloat64Array([0.0]),
		PackedFloat64Array([sqrt(0.5)]), 100
	)
	_check(sample["ids"] == ids, "restored ids match")
	if _failed:
		quit(1)
		return
	print("RustConveyor GDExtension contract passed")
	quit(0)


func _test_multimesh_upload(network: Object) -> void:
	var mesh: BoxMesh = BoxMesh.new()
	mesh.size = Vector3(0.1, 0.2, 0.3)
	var batch: MultiMesh = MultiMesh.new()
	batch.transform_format = MultiMesh.TRANSFORM_3D
	batch.mesh = mesh
	batch.instance_count = 8
	var transforms: Array[Transform3D] = [
		Transform3D(Basis.from_euler(Vector3(0.3, -0.4, 0.5)).scaled(Vector3(2, 1, 3)),
			Vector3(-10, 4, 3)),
		Transform3D(Basis.IDENTITY, Vector3(12, -2, 5))
	]
	_check(network.call("upload_multimesh", batch, transforms), "upload_multimesh 2")
	_check(batch.visible_instance_count == 2, "multimesh visible_instance_count 2")
	var expected: AABB = (transforms[0] * mesh.get_aabb()).merge(
		transforms[1] * mesh.get_aabb())
	_check(batch.custom_aabb.encloses(expected), "multimesh custom_aabb encloses expected")
	_check(expected.grow(0.0001).encloses(batch.custom_aabb), "multimesh custom_aabb tight")
	if DisplayServer.get_name() != "headless":
		for index: int in range(transforms.size()):
			_check(
				batch.get_instance_transform(index).is_equal_approx(transforms[index]),
				"multimesh transform %d" % index,
			)
	batch.instance_count = 1
	_check(not network.call("upload_multimesh", batch, transforms), "multimesh rejects overflow")
	transforms.resize(1)
	_check(network.call("upload_multimesh", batch, transforms), "upload_multimesh 1")
	_check(batch.custom_aabb.encloses(transforms[0] * mesh.get_aabb()), "multimesh aabb 1")
	transforms.clear()
	_check(network.call("upload_multimesh", batch, transforms), "upload_multimesh empty")
	_check(batch.visible_instance_count == 0, "multimesh visible_instance_count 0")


func _test_identity_limit() -> void:
	var network: Object = ClassDB.instantiate("RustConveyorNetwork")
	_check(not network.call("set_identity_limit", 7)["ok"], "limit before configure rejected")
	_check(network.call("configure", 1.0, 1.0 / 60.0, 0.25)["ok"], "limit configure")
	_check(network.call("set_identity_limit", 7)["ok"], "set_identity_limit 7")
	var before: PackedByteArray = network.call("snapshot")
	for invalid: int in [0, -1]:
		_check(not network.call("set_identity_limit", invalid)["ok"], "invalid limit %d" % invalid)
		_check(network.call("snapshot") == before, "invalid limit preserves snapshot")
	_check(network.call(
		"add_segment", 1, 0.5, PackedInt64Array(), PackedFloat64Array(), 1, 1
	)["ok"], "limit add_segment")
	before = network.call("snapshot")
	_check(not network.call("insert_items", 1, 0, PackedInt64Array([6, 8]), 1)["ok"], "limit rejects [6,8]")
	_check(network.call("snapshot") == before, "limit rejected insert preserves snapshot")
	_check(not network.call("insert_items", 1, 0, PackedInt64Array([8]), 1)["ok"], "limit rejects [8]")
	_check(network.call("insert_items", 1, 0, PackedInt64Array([7]), 1)["ok"], "limit accepts [7]")
	before = network.call("snapshot")
	_check(not network.call("set_identity_limit", 6)["ok"], "limit below high-water rejected")
	_check(network.call("snapshot") == before, "rejected lower limit preserves snapshot")
	var restored: Object = ClassDB.instantiate("RustConveyorNetwork")
	_check(restored.call("restore", before)["ok"], "restore preserves limit")
	_check(restored.call("snapshot") == before, "restored snapshot matches")
	_check(not restored.call("insert_items", 1, 0, PackedInt64Array([8]), 1)["ok"], "restored rejects [8]")
	const MAX_INTEGER: int = 9223372036854775807
	var bounded: Object = ClassDB.instantiate("RustConveyorNetwork")
	_check(bounded.call("configure", 1.0, 1.0 / 60.0, 0.25)["ok"], "bounded configure")
	_check(bounded.call("set_identity_limit", MAX_INTEGER - 1)["ok"], "bounded limit")
	_check(bounded.call("initialize_clock", 0, MAX_INTEGER - 2)["ok"], "bounded clock")
	_check(bounded.call(
		"add_segment", 1, 0.5, PackedInt64Array(), PackedFloat64Array(), 1, 1
	)["ok"], "bounded add_segment")
	var result: Dictionary = bounded.call(
		"tick", PackedInt64Array([1, 0, 1, 1]), PackedInt64Array()
	)
	_check(
		result["ok"] and result["produced"] == PackedInt64Array([1, 0, MAX_INTEGER - 1]),
		"bounded produces MAX-1",
	)
	var checkpoint: PackedByteArray = bounded.call("snapshot")
	var continued: Object = ClassDB.instantiate("RustConveyorNetwork")
	_check(continued.call("restore", checkpoint)["ok"], "continued restore")
	_check(continued.call("set_identity_limit", MAX_INTEGER - 1)["ok"], "continued set limit")
	_check(
		not continued.call("insert_items", 1, 0, PackedInt64Array([MAX_INTEGER]), 1)["ok"],
		"continued rejects MAX",
	)
	for index: int in range(40):
		result = continued.call("tick", PackedInt64Array(), PackedInt64Array())
		if not result["ok"]:
			break
	_check(not result["ok"] and not result.has("produced"), "exhaustion stops without produced")
	_check(continued.call("last_identity") == MAX_INTEGER - 1, "last_identity preserved")
	_check(not continued.call("set_identity_limit", MAX_INTEGER - 1)["ok"], "stopped rejects limit")


func _test_manifest_and_provenance() -> void:
	var network: Object = ClassDB.instantiate("RustConveyorNetwork")
	var result: Dictionary = network.call("configure", 1.0, 1.0 / 60.0, 0.25)
	_check(result["ok"], "manifest configure")
	result = network.call(
		"add_segment", 1, 0.5, PackedInt64Array([71]), PackedFloat64Array([0.5]), 1, 3
	)
	_check(result["ok"], "manifest add_segment 1")
	result = network.call(
		"add_segment", 2, 0.5, PackedInt64Array(), PackedFloat64Array(), 3, 1
	)
	_check(result["ok"], "manifest add_segment 2")
	result = network.call("item_entry_route", 71)
	_check(result["ok"] and not result["known"] and result["input"] == -1, "seeded entry unknown")
	result = network.call("link_segments", 1, 2, 2, 1)
	_check(result["ok"], "manifest link")
	result = network.call(
		"tick", PackedInt64Array([1, 0, 0, 2]), PackedInt64Array([2, 0, 0, 3])
	)
	_check(result["ok"], "manifest tick")
	_check(result["transferred"] == PackedInt64Array([1, 2, 2, 1, 71]), "manifest transferred")
	var layout: Dictionary = network.call("layout")
	_check(layout["ok"], "manifest layout ok")
	_check(layout["segment_specs"] == PackedInt64Array([1, 1, 3, 2, 3, 1]), "layout specs")
	_check(layout["producers"] == PackedInt64Array([1, 0, 0, 2]), "layout producers")
	_check(layout["consumers"] == PackedInt64Array([2, 0, 0, 3]), "layout consumers")
	_check(layout["links"] == PackedInt64Array([1, 2, 2, 1]), "layout links")
	result = network.call("item_entry_route", 71)
	_check(
		result["ok"] and result["known"] and result["segment"] == 2 and result["input"] == 1,
		"transferred entry route",
	)
	var sample: Dictionary = network.call(
		"sample_ranges", PackedInt64Array([2]), PackedFloat64Array([0.0]),
		PackedFloat64Array([0.5]), 1
	)
	_check(sample["entry_slots"] == PackedInt64Array([1]), "sample entry_slots")
	var restored: Object = ClassDB.instantiate("RustConveyorNetwork")
	var bytes: PackedByteArray = network.call("snapshot")
	result = restored.call("restore", bytes)
	_check(result["ok"], "manifest restore")
	_check(restored.call("item_entry_route", 71) == network.call("item_entry_route", 71), "route survives restore")
	var restored_layout: Dictionary = restored.call("layout")
	_check(restored_layout["producers"] == layout["producers"], "restored producers")
	_check(restored_layout["consumers"] == layout["consumers"], "restored consumers")
	result = restored.call("restore", bytes.slice(0, bytes.size() - 1))
	_check(not result["ok"], "manifest reject corrupt restore")
	_check(
		restored.call("item_entry_route", 71) == network.call("item_entry_route", 71),
		"corrupt restore preserves route",
	)


func _test_weighted_paths() -> void:
	var network: Object = ClassDB.instantiate("RustConveyorNetwork")
	_check(network.call("configure", 1.0, 1.0 / 60.0, 0.25)["ok"], "weighted configure")
	_check(network.call("set_identity_limit", 1000)["ok"], "weighted identity limit")
	var l0: float = 0.5
	var l1: float = sqrt(0.5)
	var l2: float = 0.75
	var total: float = l0 + l1 + l2
	var result: Dictionary = network.call(
		"add_path",
		1,
		PackedInt64Array([101, 102, 103]),
		PackedFloat64Array([l0, l1, l2]),
		PackedInt64Array([202, 201]),
		PackedFloat64Array([total, 0.2]),
		1,
		1,
	)
	_check(result["ok"], "add_path")
	var loc0: Dictionary = network.call("piece_location", 101)
	_check(loc0["ok"] and loc0["segment"] == 1 and loc0["rank"] == 0, "piece_location 101")
	_check(absf(loc0["start"]) < 0.00000001 and absf(loc0["length"] - l0) < 0.00000001, "piece 101 metrics")
	var loc1: Dictionary = network.call("piece_location", 102)
	_check(loc1["ok"] and loc1["segment"] == 1 and loc1["rank"] == 1, "piece_location 102")
	_check(absf(loc1["start"] - l0) < 0.00000001 and absf(loc1["length"] - l1) < 0.00000001, "piece 102 metrics")
	var at_start: Dictionary = network.call("piece_at", 1, 0.0)
	_check(at_start["ok"] and at_start["piece"] == 101, "piece_at start")
	var at_boundary: Dictionary = network.call("piece_at", 1, l0)
	_check(at_boundary["ok"] and at_boundary["piece"] == 102, "piece_at boundary downstream")
	var at_end: Dictionary = network.call("piece_at", 1, total)
	_check(at_end["ok"] and at_end["piece"] == 103, "piece_at terminal outlet")
	var on_path_1: Dictionary = network.call("locate_on_path", 201)
	_check(
		on_path_1["ok"] and on_path_1["piece"] == 101 and absf(on_path_1["position"] - 0.2) < 0.00000001,
		"locate_on_path 201",
	)
	var on_path_2: Dictionary = network.call("locate_on_path", 202)
	_check(
		on_path_2["ok"] and on_path_2["piece"] == 103 and absf(on_path_2["position"] - l2) < 0.00000001,
		"locate_on_path 202",
	)
	var before: PackedByteArray = network.call("snapshot")
	_check(
		not network.call("add_path", 9, PackedInt64Array([104]), PackedFloat64Array([0.5, 0.5]), PackedInt64Array(), PackedFloat64Array(), 1, 1)["ok"],
		"reject mismatched piece arrays",
	)
	_check(
		not network.call("add_path", 9, PackedInt64Array([0]), PackedFloat64Array([0.5]), PackedInt64Array(), PackedFloat64Array(), 1, 1)["ok"],
		"reject zero piece id",
	)
	_check(
		not network.call("add_path", 9, PackedInt64Array([101]), PackedFloat64Array([0.5]), PackedInt64Array(), PackedFloat64Array(), 1, 1)["ok"],
		"reject duplicate piece id",
	)
	_check(
		not network.call("add_path", 9, PackedInt64Array([1001]), PackedFloat64Array([0.5]), PackedInt64Array(), PackedFloat64Array(), 1, 1)["ok"],
		"reject piece id over limit",
	)
	_check(not network.call("split_before", 101, 2, 3)["ok"], "reject split_before rank 0")
	_check(network.call("snapshot") == before, "weighted rejections preserve snapshot")
	var split_res: Dictionary = network.call("split_before", 102, 2, 3)
	_check(split_res["ok"], "split_before 102")
	_check(split_res["retired"] == PackedInt64Array([1]), "split retired")
	_check(split_res["created"] == PackedInt64Array([2, 3]), "split created")
	_check(split_res["visited_nodes"] > 0, "split visited_nodes")
	_check(network.call("piece_location", 101)["segment"] == 2, "piece 101 moved to seg 2")
	_check(network.call("piece_location", 102)["segment"] == 3, "piece 102 moved to seg 3")
	_check(network.call("piece_location", 103)["segment"] == 3, "piece 103 moved to seg 3")
	var on_path_after_split: Dictionary = network.call("locate_on_path", 202)
	_check(
		on_path_after_split["ok"]
		and on_path_after_split["piece"] == 103
		and absf(on_path_after_split["position"] - l2) < 0.00000001,
		"locate_on_path 202 after split",
	)
	var join_res: Dictionary = network.call("join_paths", 2, 3, 4)
	_check(join_res["ok"], "join_paths 2+3->4")
	_check(join_res["retired"] == PackedInt64Array([2, 3]), "join retired")
	_check(join_res["created"] == PackedInt64Array([4]), "join created")
	_check(network.call("piece_location", 102)["segment"] == 4, "piece 102 moved to seg 4")
	_check(network.call("piece_location", 102)["rank"] == 1, "piece 102 rank 1")
	var gaps_res: Dictionary = network.call(
		"add_path_gaps",
		5,
		PackedInt64Array([105, 106]),
		PackedFloat64Array([0.6, 0.4]),
		PackedInt64Array([203]),
		PackedFloat64Array([0.25]),
		PackedFloat64Array([0.0]),
		1,
		1,
	)
	_check(gaps_res["ok"], "add_path_gaps")
	var on_gap_path: Dictionary = network.call("locate_on_path", 203)
	_check(
		on_gap_path["ok"] and on_gap_path["piece"] == 106 and absf(on_gap_path["position"] - 0.15) < 0.00000001,
		"locate_on_path 203",
	)
	var checkpoint: PackedByteArray = network.call("snapshot")
	var restored: Object = ClassDB.instantiate("RustConveyorNetwork")
	_check(restored.call("restore", checkpoint)["ok"], "weighted restore")
	_check(restored.call("piece_location", 102)["segment"] == 4, "restored piece 102")
	_check(restored.call("locate_on_path", 203)["piece"] == 106, "restored item 203 piece")
	_check(absf(restored.call("locate_on_path", 203)["position"] - 0.15) < 0.00000001, "restored item 203 pos")


func _test_mid_belt_exchange() -> void:
	var network: Object = ClassDB.instantiate("RustConveyorNetwork")
	_check(network.call("configure", 1.0, 1.0 / 60.0, 0.25)["ok"], "mid_belt configure")
	_check(
		network.call(
			"add_path",
			1,
			PackedInt64Array([10, 11]),
			PackedFloat64Array([1.0, 1.0]),
			PackedInt64Array([1, 2]),
			PackedFloat64Array([1.75, 0.25]),
			1,
			1,
		)["ok"],
		"mid_belt add_path",
	)
	_check(network.call("insert_item_at", 1, 1.0, 3)["ok"], "mid_belt insert_item_at 1.0")
	_check(not network.call("insert_item_at", 1, 1.1, 4)["ok"], "mid_belt spacing violation rejected")
	_check(network.call("insert_item_on_piece", 11, 0.5, 4)["ok"], "mid_belt insert_item_on_piece")
	var ext_one: Dictionary = network.call("extract_item", 3)
	_check(
		ext_one["ok"] and ext_one["segment"] == 1 and absf(ext_one["position"] - 1.0) < 0.00000001,
		"mid_belt extract_item 3",
	)
	var ext_piece: Dictionary = network.call("extract_items_on_piece", 11, 0.0, 1.0, 4)
	_check(
		ext_piece["ok"] and ext_piece["ids"] == PackedInt64Array([1, 4]),
		"mid_belt extract_items_on_piece",
	)
	var ext_range: Dictionary = network.call("extract_items_in_range", 1, 0.0, 1.0, 4)
	_check(
		ext_range["ok"] and ext_range["ids"] == PackedInt64Array([2]),
		"mid_belt extract_items_in_range",
	)


func _test_split_routing_and_tags() -> void:
	var network: Object = ClassDB.instantiate("RustConveyorNetwork")
	_check(network.call("configure", 1.0, 1.0 / 60.0, 0.25)["ok"], "2b configure")
	_check(network.call("add_segment", 1, 1.0, PackedInt64Array(), PackedFloat64Array(), 1, 2)["ok"], "2b split seg")
	_check(network.call("add_segment", 2, 1.0, PackedInt64Array(), PackedFloat64Array(), 1, 1)["ok"], "2b out 0")
	_check(network.call("add_segment", 3, 1.0, PackedInt64Array(), PackedFloat64Array(), 1, 1)["ok"], "2b out 1")
	_check(network.call("link_segments", 1, 0, 2, 0)["ok"], "2b link 0")
	_check(network.call("link_segments", 1, 1, 3, 0)["ok"], "2b link 1")
	_check(network.call("set_split_filter", 1, PackedInt64Array([7, -1]), true)["ok"], "2b set_split_filter")
	_check(network.call("insert_item_at_with_tag", 1, 0.9, 10, 7)["ok"], "2b insert tag 7")
	_check(network.call("insert_item_at_with_tag", 1, 0.5, 11, 3)["ok"], "2b insert tag 3")
	_check(network.call("item_tag", 10)["tag"] == 7, "2b item_tag 10")
	for _i: int in range(60):
		_check(network.call("tick", PackedInt64Array(), PackedInt64Array())["ok"], "2b tick")
	var s2: Dictionary = network.call("sample_ranges", PackedInt64Array([2]), PackedFloat64Array([0.0]), PackedFloat64Array([1.0]), 8)
	var s3: Dictionary = network.call("sample_ranges", PackedInt64Array([3]), PackedFloat64Array([0.0]), PackedFloat64Array([1.0]), 8)
	_check(s2["ids"] == PackedInt64Array([10]) and s2["tags"] == PackedInt64Array([7]), "2b filtered to out 0")
	_check(s3["ids"] == PackedInt64Array([11]) and s3["tags"] == PackedInt64Array([3]), "2b overflow to out 1")


func _test_tiered_belts() -> void:
	var network: Object = ClassDB.instantiate("RustConveyorNetwork")
	_check(network.call("configure", 1.0, 1.0 / 60.0, 0.25)["ok"], "2c configure")
	_check(network.call("add_segment", 1, 1.0, PackedInt64Array([1]), PackedFloat64Array([0.0]), 1, 1)["ok"], "2c add seg 1")
	_check(network.call("add_segment", 2, 1.0, PackedInt64Array(), PackedFloat64Array(), 1, 1)["ok"], "2c add seg 2")
	_check(network.call("set_segment_speed", 1, 2.0, 1.0 / 60.0)["ok"], "2c set seg 1 2x")
	_check(network.call("segment_step_units", 1)["step_units"] == 128000, "2c seg 1 step 128000")
	_check(network.call("segment_step_units", 2)["step_units"] == 64000, "2c seg 2 step 64000")
	_check(not network.call("join_segments", 1, 2, 3)["ok"], "2c reject join speed mismatch")
	_check(network.call("link_segments", 1, 0, 2, 0)["ok"], "2c link fast->slow")
	for _i: int in range(60):
		_check(network.call("tick", PackedInt64Array(), PackedInt64Array())["ok"], "2c tick")
	var loc: Dictionary = network.call("locate_item", 1)
	_check(loc["ok"] and loc["segment"] == 2 and absf(loc["position"] - 0.5) < 0.000001, "2c fast->slow pos 0.5")
	var bytes: PackedByteArray = network.call("snapshot")
	var restored: Object = ClassDB.instantiate("RustConveyorNetwork")
	_check(restored.call("restore", bytes)["ok"], "2c restore")
	_check(restored.call("segment_step_units", 1)["step_units"] == 128000, "2c restored seg 1 step")
	_check(restored.call("segment_step_units", 2)["step_units"] == 64000, "2c restored seg 2 step")
