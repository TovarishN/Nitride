"""Hand-checked source-mapping and preservation contracts."""
import unittest
from recovery_corpus import Edit, map_span, preservation, inverse_span, semantic_items
from recovery_compare import quality_failures


class MappingTests(unittest.TestCase):
    def test_insertion_moves_following_item_but_not_previous(self):
        edit = Edit(3, 3, "𝑥")
        self.assertEqual(map_span([0, 3], edit), [0, 3])
        self.assertEqual(map_span([3, 7], edit), [7, 11])
        self.assertIsNone(map_span([2, 6], edit))

    def test_deletion_excludes_only_overlapping_units(self):
        edit = Edit(4, 7, "")
        self.assertEqual(map_span([0, 4], edit), [0, 4])
        self.assertEqual(map_span([7, 12], edit), [4, 9])
        self.assertIsNone(map_span([3, 8], edit))

    def test_preservation_checks_structure_and_identity_not_names(self):
        before = [{"span": [0, 3], "shape": "a"}, {"span": [4, 7], "shape": "b"}, {"span": [8, 11], "shape": "b"}]
        after = [{"span": [0, 3], "shape": "wrong"}, {"span": [7, 10], "shape": "b"}, {"span": [11, 14], "shape": "b"}]
        self.assertEqual(preservation(before, after, Edit(3, 3, "xxx")), {"eligible": 3, "preserved": 2})


class SemanticMappingTests(unittest.TestCase):
    def test_unchanged_hir_binding_and_origins_survive_inserted_utf8(self):
        def observation(delta):
            return {"nodes":[{"span":[8+delta,12+delta],"item":True}],
                "hir":[{"id":0,"kind":"reference","type":"Scalar","span":[8+delta,11+delta],"symbol":2,"args":[],"origins":[[8+delta,11+delta],[100,104]],"origin_rewrites":[False,True]}],
                "bindings":[{"namespace":"value","span":[8+delta,11+delta],"symbol":2}],"statements":[{"value":0}]}
        before = semantic_items(observation(0))
        edit = Edit(5,5,"😀")
        after = semantic_items(observation(4), edit)
        self.assertEqual(preservation(before,after,edit),{"eligible":1,"preserved":1})
        damaged = observation(4)
        damaged["hir"][0]["type"] = "<error>"
        self.assertEqual(preservation(before,semantic_items(damaged,edit),edit)["preserved"],0)

    def test_nested_items_and_zero_width_edits_use_source_identity(self):
        edit = Edit(4,4,"x")
        self.assertIsNone(map_span([0,10],edit))
        self.assertEqual(map_span([0,4],edit),[0,4])
        self.assertEqual(map_span([4,8],edit),[5,9])
        self.assertEqual(inverse_span([5,9],edit),[4,8])
        self.assertIsNone(inverse_span([3,6],edit))

    def test_lost_source_coverage_fails_the_quality_gate(self):
        self.assertEqual(quality_failures({"xml:insert": {"coverage_failures":0}}),[])
        self.assertEqual(quality_failures({"xml:insert": {"coverage_failures":1}}),["xml:insert: source coverage failure"])


if __name__ == "__main__":
    unittest.main()
