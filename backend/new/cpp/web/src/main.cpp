// @ID@: a small web server with cpp-httplib. Run it (Ctrl+F9) and open
// http://localhost:8080 in a browser. Ctrl+C in the terminal stops it.
// CMake downloads cpp-httplib (one header) the first time.
#include <atomic>
#include <iostream>
#include <string>
#include <httplib.h>

int main()
{
    httplib::Server svr;
    std::atomic<int> visits{0};

    svr.Get("/", [&](const httplib::Request&, httplib::Response& res) {
        int n = ++visits;
        res.set_content("<h1>Hello from C++</h1><p>Visit number " + std::to_string(n) +
                        ".</p><p>Try <a href=\"/hello/Ada\">/hello/Ada</a> or <a href=\"/api/time\">/api/time</a>.</p>",
                        "text/html");
    });
    // a part of the path as a value: /hello/<name>
    svr.Get(R"(/hello/(\w+))", [](const httplib::Request& req, httplib::Response& res) {
        res.set_content("Hello, " + req.matches[1].str() + "!\n", "text/plain");
    });
    svr.Get("/api/time", [](const httplib::Request&, httplib::Response& res) {
        res.set_content("{\"seconds\": " + std::to_string(std::time(nullptr)) + "}\n", "application/json");
    });

    std::cout << "Listening on http://localhost:8080 (Ctrl+C stops it)\n";
    if (!svr.listen("127.0.0.1", 8080)) {   // this computer only: not the whole network
        std::cerr << "@ID@: couldn't listen on port 8080 (is something else using it?)\n";
        return 1;
    }
}
