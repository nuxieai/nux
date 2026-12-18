local Nuxie = require("nuxie")

return function(context)
    return {
        performAction = function(self, invocation)
            Nuxie.trigger("purchase_tapped", {
                productId = "pro",
                quantity = 2,
            })
            Nuxie.trigger("rating_selected", 5)
            Nuxie.responses.set(context, "signup.plan", "pro")
            Nuxie.command("custom.analytics", {
                cohort = "a",
            })
            -- Product-invalid on purpose: the generic Rust transport accepts
            -- this shape and the Swift product interpreter owns rejection.
            Nuxie.command("$response_set", {
                field = 42,
            })
        end,
    }
end
