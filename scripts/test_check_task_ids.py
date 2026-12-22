import importlib.util
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location(
    "check_task_ids", Path(__file__).with_name("check-task-ids.py"))
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)

TASKS = "| 编号 | 内容 |\n|---|---|\n| F-1063 | 键盘 |\n| F-1064 | 零分配 |\n"


class CheckTaskIds(unittest.TestCase):
    def test_正常(self):
        self.assertEqual(mod.problems(TASKS, ["fix: 键盘（F-1063）"]), [])

    def test_重复编号(self):
        dup = TASKS + "| F-1063 | 液态玻璃胶囊 |\n"
        self.assertEqual(len(mod.problems(dup, [])), 1)

    def test_提交引用了未登记编号(self):
        found = mod.problems(TASKS, ["feat(ui): 胶囊拖动（F-1069）"])
        self.assertEqual(len(found), 1)
        self.assertIn("F-1069", found[0])


if __name__ == "__main__":
    unittest.main()
