return function(_context)
    return {
        init = function(self)
            self.path = Path.new()
            self.path:moveTo(Vector(0, 0))
            self.path:lineTo(Vector(18, 0))
            self.path:lineTo(Vector(18, 12))
            self.path:close()
            self.paint = Paint.with({ color = 0xff7f33cc })
            return true
        end,
        draw = function(self, renderer)
            renderer:save()
            renderer:transform(Mat2D.withTranslation(24, 18))
            renderer:drawPath(self.path, self.paint)
            renderer:restore()
        end,
    }
end
