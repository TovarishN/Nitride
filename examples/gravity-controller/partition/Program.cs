static void Check(double actual, double expected)
{
    if (BitConverter.DoubleToInt64Bits(actual) != BitConverter.DoubleToInt64Bits(expected))
        throw new Exception($"Bit mismatch: {actual:R} != {expected:R}");
}
static double[] Sample(int region,int i)
{
    double target = region==0
        ? i switch {0=>-0.0,1=>0.0,2=>0.5,3=>Math.BitDecrement(0.5),_=>i%2049/4096.0}
        : i switch {0=>Math.BitIncrement(0.5),1=>1.0,_=>0.5+(i%2048+1)/4096.0};
    return new[] {target,i%2==0?0.0:-0.0,1.0,4.0,2.0,4.0+i%5};
}
var output = new double[1];
for (int i=0;i<4096;++i)
{
    // Alternate regions to exercise dispatch across successive calls.
    for (int region=0;region<2;++region)
    {
        double[] input=Sample(region,i);
        double spring=input[3]*(input[0]-input[1]);
        double desired=region==0?spring:spring-input[4]*input[2];
        double upper=input[5]<desired?input[5]:desired;
        double torque=-input[5]>upper?-input[5]:upper;
        if (NitridePartitionedPlan.Evaluate(input,output)!=(region,2))
            throw new Exception("Wrong region or variant");
        Check(output[0],torque);
        if (NitridePartitionedPlan.Evaluate(input,input.AsSpan(0,1))!=(region,2))
            throw new Exception("Wrong overlapping dispatch");
        Check(input[0],torque);
    }
}
foreach (var (index,value) in new[] {(0,-double.Epsilon),(0,Math.BitIncrement(1.0)),(2,0.0),(5,9.0)})
{
    double[] input=Sample(0,2);
    input[index]=value;
    output[0]=123;
    try {
        NitridePartitionedPlan.Evaluate(input,output);
        throw new Exception("Expected outside-domain error");
    } catch (ArgumentOutOfRangeException e) {
        if (!e.Message.Contains($"outside certified domain slot {index}",StringComparison.Ordinal)) throw;
    }
    Check(output[0],123);
}
double[] bad=Sample(0,2);
bad[0]=-1.0;
bad[4]=double.NaN;
try {
    NitridePartitionedPlan.Evaluate(bad,output);
    throw new Exception("Expected nonfinite error before domain error");
} catch (ArithmeticException e) {
    if (!e.Message.Contains("nonfinite input slot 4",StringComparison.Ordinal)) throw;
}
Check(output[0],123);
try {
    NitridePartitionedPlan.Evaluate(bad.AsSpan(0,5),output);
    throw new Exception("Expected span length error");
} catch (ArgumentException) {}
Check(output[0],123);
var wrong=new[] {123.0,456.0,789.0};
try {
    NitridePartitionedPlan.Evaluate(Sample(0,0),wrong);
    throw new Exception("Private roots must not be public");
} catch (ArgumentException) {}
Check(wrong[0],123); Check(wrong[1],456); Check(wrong[2],789);
if (NitridePartitionedPlan.Evaluate(Sample(0,2),output)!=(0,2)) throw new Exception("Boundary");
Check(output[0],2.0);
if (NitridePartitionedPlan.Evaluate(Sample(1,0),output)!=(1,2)) throw new Exception("Adjacent boundary");
Check(output[0],4.440892098500626e-16);
Console.WriteLine("8192 adaptive partition C# cases passed; exact boundary, region/variant, signed zeros, overlap and rejection atomicity verified.");
