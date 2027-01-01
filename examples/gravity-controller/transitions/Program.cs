static void Check(double actual,double expected)
{
    if (BitConverter.DoubleToInt64Bits(actual)!=BitConverter.DoubleToInt64Bits(expected))
        throw new Exception($"Bit mismatch: {actual:R} != {expected:R}");
}
static double[] Row(double target)=>new[]{target,0.0,0.0,4.0,2.0,4.0};
static double[] Sample(int i)
{
    int phase=i%128;
    double target=phase<=64?-0.5+phase/64.0:0.5-(phase-64)/64.0;
    return new[]{target,i%2==0?0.0:-0.0,0.0,4.0,2.0,4.0+i%5};
}
var runner=new NitrideTransitionPlan();
var overlap=new NitrideTransitionPlan();
var output=new double[1];
int previous=-1,switches=0;
uint dwell=0;
for(int i=0;i<8192;++i)
{
    double[] input=Sample(i);
    int region=input[0]>0?1:0;
    double spring=input[3]*(input[0]-input[1]);
    double desired=region==0?-spring:spring;
    double upper=input[5]<desired?input[5]:desired;
    double torque=-input[5]>upper?-input[5]:upper;
    if(previous!=region) {if(previous>=0) ++switches;previous=region;dwell=1;} else ++dwell;
    if(runner.Evaluate(input,output)!=(region,2)) throw new Exception("Wrong region/variant");
    Check(output[0],torque);
    if(overlap.Evaluate(input,input.AsSpan(0,1))!=(region,2)) throw new Exception("Wrong overlapping dispatch");
    Check(input[0],torque);
    if(runner.PreviousRegion!=previous || runner.AcceptedDwell!=dwell ||
       overlap.PreviousRegion!=previous || overlap.AcceptedDwell!=dwell)
        throw new Exception("Wrong accepted state");
}
if(switches!=128) throw new Exception("Wrong switch count");
runner.Reset();
if(runner.PreviousRegion!=-1 || runner.AcceptedDwell!=0) throw new Exception("Reset failed");
void Reject<T>(double[] input,string message) where T:Exception
{
    int before=runner.PreviousRegion;
    uint accepted=runner.AcceptedDwell;
    output[0]=123;
    try {
        runner.Evaluate(input,output);
        throw new Exception("Expected rejection");
    } catch(T e) {
        if(!e.Message.Contains(message,StringComparison.Ordinal)) throw;
    }
    Check(output[0],123);
    if(runner.PreviousRegion!=before || runner.AcceptedDwell!=accepted) throw new Exception("State changed on failure");
}
runner.Evaluate(Row(-0.03125),output);
Check(output[0],0.125);
Reject<InvalidOperationException>(Row(0.03125),"minimum region dwell");
runner.Evaluate(Row(-0.015625),output);
runner.Evaluate(Row(0.015625),output);
Check(output[0],0.0625);
Reject<InvalidOperationException>(Row(-0.015625),"minimum region dwell");
Reject<ArithmeticException>(Row(0.5),"transition output delta 0");
Reject<ArgumentOutOfRangeException>(Row(0.6),"outside certified domain slot 0");
Reject<ArithmeticException>(Row(double.NaN),"nonfinite input slot 0");
Reject<ArgumentException>(Row(0.0)[..5],"span length mismatch");
var wrong=new[]{123.0,456.0,789.0};
try {runner.Evaluate(Row(0.03),wrong);throw new Exception("Expected output length failure");}
catch(ArgumentException){}
Check(wrong[0],123);Check(wrong[1],456);Check(wrong[2],789);
if(runner.PreviousRegion!=1 || runner.AcceptedDwell!=1) throw new Exception("State changed after wrong output length");
runner.Evaluate(Row(0.03125),output);
runner.Evaluate(Row(-0.03125),output);
if(runner.PreviousRegion!=0 || runner.AcceptedDwell!=1) throw new Exception("Switch recovery failed");
runner.Reset();
runner.Evaluate(Row(-0.0),output);
Check(output[0],0.0);
runner.Evaluate(Row(0.0),output);
Check(output[0],-0.0);
if(runner.Evaluate(Row(Math.BitIncrement(0.0)),output)!=(1,2)) throw new Exception("Adjacent boundary dispatch");
Check(output[0],4.0*double.Epsilon);
Console.WriteLine("8192 transition C# cases passed, 128 switches; overlap, signed zeros, step/dwell rejection, reset and atomic state verified.");
