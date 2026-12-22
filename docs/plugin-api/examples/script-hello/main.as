// The smallest script mod: a widget with the time of day.
void Main() {
    UI::AddWidget("hello", "Hello", vec2(1, 0)); // top right
    print("Hello from a script");
}

void RenderWidget(const string &in id) {
    UI::Text("Hello, it is " + Time::Format("%H:%M"));
}
