extends SceneTree

var _identity_limit_passed: bool = false

func _initialize() -> void:
	if not ClassDB.class_exists("RustConveyorNetwork"):
		push_error("RustConveyorNetwork is not registered")
		quit(1)
		return
	var network: Object = ClassDB.instantiate("RustConveyorNetwork")
	if not network.has_method("item_entry_route"):
		push_error("item_entry_route is missing from the bridge")
		quit(1)
		return
	if not network.has_method("set_identity_limit"):
		push_error("set_identity_limit is missing from the bridge")
		quit(1)
		return
	if not network.has_method("upload_multimesh"):
		push_error("upload_multimesh is missing from the bridge")
		quit(1)
		return
	_test_multimesh_upload(network)
	_test_identity_limit()
	if not _identity_limit_passed:
		quit(1)
		return
	_test_manifest_and_provenance()
	var result: Dictionary = network.call("configure", 1.0, 1.0 / 60.0, 0.25)
	assert(result.get("ok", false))
	result = network.call(
		"add_segment", 1, sqrt(0.5), PackedInt64Array([41]), PackedFloat64Array([0.0]), 1, 1
	)
	assert(result.get("ok", false))
	for index: int in range(30):
		result = network.call("tick", PackedInt64Array(), PackedInt64Array())
		assert(result.get("ok", false))
	var sample: Dictionary = network.call(
		"sample_ranges", PackedInt64Array([1]), PackedFloat64Array([0.0]),
		PackedFloat64Array([sqrt(0.5)]), 100
	)
	assert(sample.get("ok", false))
	var ids: PackedInt64Array = sample["ids"]
	var positions: PackedFloat64Array = sample["positions"]
	assert(ids == PackedInt64Array([41]))
	assert(absf(positions[0] - 0.5) < 0.00000001)
	var snapshot: PackedByteArray = network.call("snapshot")
	var restored: Object = ClassDB.instantiate("RustConveyorNetwork")
	result = restored.call("restore", snapshot)
	assert(result.get("ok", false))
	var corrupt: PackedByteArray = snapshot.slice(0, snapshot.size() - 1)
	result = restored.call("restore", corrupt)
	assert(not result.get("ok", true))
	sample = restored.call(
		"sample_ranges", PackedInt64Array([1]), PackedFloat64Array([0.0]),
		PackedFloat64Array([sqrt(0.5)]), 100
	)
	assert(sample["ids"] == ids)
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
	assert(network.call("upload_multimesh", batch, transforms))
	assert(batch.visible_instance_count == 2)
	var expected: AABB = (transforms[0] * mesh.get_aabb()).merge(
		transforms[1] * mesh.get_aabb())
	assert(batch.custom_aabb.encloses(expected))
	assert(expected.grow(0.0001).encloses(batch.custom_aabb))
	if DisplayServer.get_name() != "headless":
		for index: int in range(transforms.size()):
			assert(batch.get_instance_transform(index).is_equal_approx(transforms[index]))
	batch.instance_count = 1
	assert(not network.call("upload_multimesh", batch, transforms))
	transforms.resize(1)
	assert(network.call("upload_multimesh", batch, transforms))
	assert(batch.custom_aabb.encloses(transforms[0] * mesh.get_aabb()))
	transforms.clear()
	assert(network.call("upload_multimesh", batch, transforms))
	assert(batch.visible_instance_count == 0)


func _test_identity_limit() -> void:
	var network: Object = ClassDB.instantiate("RustConveyorNetwork")
	assert(not network.call("set_identity_limit", 7)["ok"])
	assert(network.call("configure", 1.0, 1.0 / 60.0, 0.25)["ok"])
	assert(network.call("set_identity_limit", 7)["ok"])
	var before: PackedByteArray = network.call("snapshot")
	for invalid: int in [0, -1]:
		assert(not network.call("set_identity_limit", invalid)["ok"])
		assert(network.call("snapshot") == before)
	assert(network.call(
		"add_segment", 1, 0.5, PackedInt64Array(), PackedFloat64Array(), 1, 1
	)["ok"])
	before = network.call("snapshot")
	assert(not network.call("insert_items", 1, 0, PackedInt64Array([6, 8]), 1)["ok"])
	assert(network.call("snapshot") == before)
	assert(not network.call("insert_items", 1, 0, PackedInt64Array([8]), 1)["ok"])
	assert(network.call("insert_items", 1, 0, PackedInt64Array([7]), 1)["ok"])
	before = network.call("snapshot")
	assert(not network.call("set_identity_limit", 6)["ok"])
	assert(network.call("snapshot") == before)
	var restored: Object = ClassDB.instantiate("RustConveyorNetwork")
	assert(restored.call("restore", before)["ok"])
	assert(restored.call("snapshot") == before)
	assert(not restored.call("insert_items", 1, 0, PackedInt64Array([8]), 1)["ok"])
	const MAX_INTEGER: int = 9223372036854775807
	var bounded: Object = ClassDB.instantiate("RustConveyorNetwork")
	assert(bounded.call("configure", 1.0, 1.0 / 60.0, 0.25)["ok"])
	assert(bounded.call("set_identity_limit", MAX_INTEGER - 1)["ok"])
	assert(bounded.call("initialize_clock", 0, MAX_INTEGER - 2)["ok"])
	assert(bounded.call(
		"add_segment", 1, 0.5, PackedInt64Array(), PackedFloat64Array(), 1, 1
	)["ok"])
	var result: Dictionary = bounded.call(
		"tick", PackedInt64Array([1, 0, 1, 1]), PackedInt64Array()
	)
	assert(result["ok"] and result["produced"] == PackedInt64Array([1, 0, MAX_INTEGER - 1]))
	var checkpoint: PackedByteArray = bounded.call("snapshot")
	var continued: Object = ClassDB.instantiate("RustConveyorNetwork")
	assert(continued.call("restore", checkpoint)["ok"])
	assert(continued.call("set_identity_limit", MAX_INTEGER - 1)["ok"])
	assert(not continued.call("insert_items", 1, 0, PackedInt64Array([MAX_INTEGER]), 1)["ok"])
	for index: int in range(40):
		result = continued.call("tick", PackedInt64Array(), PackedInt64Array())
		if not result["ok"]:
			break
	assert(not result["ok"] and not result.has("produced"))
	assert(continued.call("last_identity") == MAX_INTEGER - 1)
	assert(not continued.call("set_identity_limit", MAX_INTEGER - 1)["ok"])
	_identity_limit_passed = true


func _test_manifest_and_provenance() -> void:
	var network: Object = ClassDB.instantiate("RustConveyorNetwork")
	var result: Dictionary = network.call("configure", 1.0, 1.0 / 60.0, 0.25)
	assert(result["ok"])
	result = network.call(
		"add_segment", 1, 0.5, PackedInt64Array([71]), PackedFloat64Array([0.5]), 1, 3
	)
	assert(result["ok"])
	result = network.call(
		"add_segment", 2, 0.5, PackedInt64Array(), PackedFloat64Array(), 3, 1
	)
	assert(result["ok"])
	result = network.call("item_entry_route", 71)
	assert(result["ok"] and not result["known"] and result["input"] == -1)
	result = network.call("link_segments", 1, 2, 2, 1)
	assert(result["ok"])
	result = network.call(
		"tick", PackedInt64Array([1, 0, 0, 2]), PackedInt64Array([2, 0, 0, 3])
	)
	assert(result["ok"])
	assert(result["transferred"] == PackedInt64Array([1, 2, 2, 1, 71]))
	var layout: Dictionary = network.call("layout")
	assert(layout["ok"])
	assert(layout["segment_specs"] == PackedInt64Array([1, 1, 3, 2, 3, 1]))
	assert(layout["producers"] == PackedInt64Array([1, 0, 0, 2]))
	assert(layout["consumers"] == PackedInt64Array([2, 0, 0, 3]))
	assert(layout["links"] == PackedInt64Array([1, 2, 2, 1]))
	result = network.call("item_entry_route", 71)
	assert(result["ok"] and result["known"] and result["segment"] == 2 and result["input"] == 1)
	var sample: Dictionary = network.call(
		"sample_ranges", PackedInt64Array([2]), PackedFloat64Array([0.0]),
		PackedFloat64Array([0.5]), 1
	)
	assert(sample["entry_slots"] == PackedInt64Array([1]))
	var restored: Object = ClassDB.instantiate("RustConveyorNetwork")
	var bytes: PackedByteArray = network.call("snapshot")
	result = restored.call("restore", bytes)
	assert(result["ok"])
	assert(restored.call("item_entry_route", 71) == network.call("item_entry_route", 71))
	var restored_layout: Dictionary = restored.call("layout")
	assert(restored_layout["producers"] == layout["producers"])
	assert(restored_layout["consumers"] == layout["consumers"])
	result = restored.call("restore", bytes.slice(0, bytes.size() - 1))
	assert(not result["ok"])
	assert(restored.call("item_entry_route", 71) == network.call("item_entry_route", 71))
