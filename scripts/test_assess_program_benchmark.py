import unittest
from scripts.assess_program_benchmark import assess


def fixture():
    pairs=[]
    for i in range(5):
        pairs.append({'before':[{'ms':10,'signature':str(j),'peak_rss_bytes':100,'unrelated':0} for j in range(20)],
                      'after':[{'ms':8,'signature':str(j),'peak_rss_bytes':140 if i==0 else 101,'unrelated':0} for j in range(20)]})
    return {'complete':True,'grouped':True,'rows':[{'bytes_target':65536,'files':8,'scenario':'literal','pairs':pairs}]}

class AssessmentTests(unittest.TestCase):
    def test_outlier_remains_visible(self):
        result=assess(fixture())[0]
        self.assertTrue(result['exact_parity'])
        self.assertTrue(result['latency_pass'])
        self.assertTrue(result['peak_median_pass'])
        self.assertFalse(result['peak_max_pass'])

    def test_control_regression_and_signature_mismatch_are_separate(self):
        report=fixture()
        report['rows'][0]['files']=1
        for pair in report['rows'][0]['pairs']:
            for sample in pair['after']:
                sample['ms']=10.6
        report['rows'][0]['pairs'][0]['after'][0]['signature']='different'
        result=assess(report)[0]
        self.assertFalse(result['exact_parity'])
        self.assertFalse(result['latency_pass'])

    def test_short_benchmark_is_not_a_formal_gate(self):
        report=fixture()
        report['rows'][0]['pairs'].pop()
        with self.assertRaises(ValueError):
            assess(report)

if __name__ == '__main__':
    unittest.main()
