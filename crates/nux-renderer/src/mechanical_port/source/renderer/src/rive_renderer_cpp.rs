/*
 * Mechanical translation of the complete pinned source file.
 * Upstream source revision: ee60b7014f1a28fa6bb5f2588cb274c273080f32
 * The literal source is retained below in declaration/order form.
 */

// /*
//  * Copyright 2022 Rive
//  */
//
// #include "rive/renderer/rive_renderer.hpp"
//
// #include "gradient.hpp"
// #include "rive_render_paint.hpp"
// #include "rive_render_path.hpp"
// #include "rive/math/math_types.hpp"
// #include "rive/math/simd.hpp"
// #include "rive/renderer/rive_render_image.hpp"
// #include "rive/profiler/profiler_macros.h"
//
// namespace rive
// {
// static rcp<RiveRenderPath> invertClockwisePath(const RiveRenderPath* path,
//                                                FillRule pathFillRule,
//                                                const Mat2D& viewMatrix,
//                                                IAABB bounds);
//
// bool RiveRenderer::IsAABB(const RawPath& path, AABB* result)
// {
//     RIVE_PROF_SCOPE_L(3)
//     // Any quadrilateral begins with a move plus 3 lines.
//     constexpr static size_t kAABBVerbCount = 4;
//     constexpr static PathVerb aabbVerbs[kAABBVerbCount] = {PathVerb::move,
//                                                            PathVerb::line,
//                                                            PathVerb::line,
//                                                            PathVerb::line};
//     Span<const PathVerb> verbs = path.verbs();
//     if (verbs.count() < kAABBVerbCount ||
//         memcmp(verbs.data(), aabbVerbs, sizeof(aabbVerbs)) != 0)
//     {
//         return false;
//     }
//
//     // Only accept extra verbs and points if every point after the quadrilateral
//     // is equal to p0.
//     Span<const Vec2D> pts = path.points();
//     for (size_t i = 4; i < pts.count(); ++i)
//     {
//         if (pts[i] != pts[0])
//         {
//             return false;
//         }
//     }
//
//     // We have a quadrilateral! Now check if it is an axis-aligned rectangle.
//     float4 corners = {pts[0].x, pts[0].y, pts[2].x, pts[2].y};
//     float4 oppositeCorners = {pts[1].x, pts[1].y, pts[3].x, pts[3].y};
//     if (simd::all(corners == oppositeCorners.zyxw) ||
//         simd::all(corners == oppositeCorners.xwzy))
//     {
//         float4 r = simd::join(simd::min(corners.xy, corners.zw),
//                               simd::max(corners.xy, corners.zw));
//         simd::store(result, r);
//         return true;
//     }
//     return false;
// }
//
// RiveRenderer::ClipElement::ClipElement(const Mat2D& matrix_,
//                                        const RiveRenderPath* path_,
//                                        FillRule fillRule_,
//                                        IAABB pixelBounds_,
//                                        std::optional<StrokeParams> stroke_,
//                                        float feather_,
//                                        bool forceClosed_)
// {
//     reset(matrix_,
//           path_,
//           fillRule_,
//           pixelBounds_,
//           stroke_,
//           feather_,
//           forceClosed_);
// }
//
// RiveRenderer::ClipElement::~ClipElement() {}
//
// void RiveRenderer::ClipElement::reset(const Mat2D& matrix_,
//                                       const RiveRenderPath* path_,
//                                       FillRule fillRule_,
//                                       IAABB pixelBounds_,
//                                       std::optional<StrokeParams> stroke_,
//                                       float feather_,
//                                       bool forceClosed_)
// {
//     matrix = matrix_;
//     rawPathMutationID = path_->getRawPathMutationID();
//     pathBounds = path_->getBounds();
//     path = ref_rcp(path_);
//     fillRule = fillRule_;
//     clipID = 0; // This gets initialized lazily.
//     pixelBounds = pixelBounds_;
//     stroke = stroke_;
//     feather = feather_;
//     forceClosed = forceClosed_;
// }
//
// bool RiveRenderer::ClipElement::isEquivalent(
//     const Mat2D& matrix_,
//     const RiveRenderPath* path_,
//     std::optional<StrokeParams> stroke_,
//     float feather_,
//     bool forceClosed_) const
// {
//     if (stroke.has_value())
//     {
//         if (!stroke_.has_value() || *stroke != *stroke_)
//         {
//             return false;
//         }
//     }
//     else if (stroke_.has_value())
//     {
//         return false;
//     }
//
//     return matrix_ == matrix &&
//            path_->getRawPathMutationID() == rawPathMutationID &&
//            path_->getFillRule() == fillRule && feather == feather_ &&
//            forceClosed == forceClosed_;
// }
//
// RiveRenderer::RiveRenderer(gpu::RenderContext* context) : m_context(context) {}
//
// RiveRenderer::~RiveRenderer() {}
//
// void RiveRenderer::save()
// {
//     // Copy the back of the stack before pushing, in case the vector grows and
//     // invalidates the reference.
//     RenderState copy = m_renderStateStack.back();
//     m_renderStateStack.push_back(copy);
// }
//
// void RiveRenderer::restore()
// {
//     assert(m_renderStateStack.size() > 1);
//     assert(m_renderStateStack.back().clipStackHeight >=
//            m_renderStateStack[m_renderStateStack.size() - 2].clipStackHeight);
//     m_renderStateStack.pop_back();
// }
//
// void RiveRenderer::transform(const Mat2D& matrix)
// {
//     m_renderStateStack.back().matrix =
//         m_renderStateStack.back().matrix * matrix;
// }
//
// void RiveRenderer::modulateOpacity(float opacity)
// {
//     m_renderStateStack.back().modulatedOpacity =
//         std::max(0.0f, m_renderStateStack.back().modulatedOpacity * opacity);
// }
//
// void RiveRenderer::drawPath(RenderPath* renderPath, RenderPaint* renderPaint)
// {
//     RIVE_PROF_SCOPE_L(2)
//     LITE_RTTI_CAST_OR_RETURN(path, RiveRenderPath*, renderPath);
//     LITE_RTTI_CAST_OR_RETURN(paint, RiveRenderPaint*, renderPaint);
//
//     if (path->getRawPath().empty())
//     {
//         return;
//     }
//
//     if (paint->getIsStroked() && m_context->frameDescriptor().strokesDisabled)
//     {
//         return;
//     }
//     if (!paint->getIsStroked() && m_context->frameDescriptor().fillsDisabled)
//     {
//         return;
//     }
//     if (paint->getIsStroked() &&
//         // Use inverse logic to ensure we abort when stroke thickness is NaN.
//         !(paint->getThickness() > 0))
//     {
//         return;
//     }
//     // Use inverse logic to ensure we abort when stroke thickness is NaN.
//     if (!(paint->getFeather() >= 0))
//     {
//         return;
//     }
//     if (m_renderStateStack.back().overallClipPixelBounds.empty())
//     {
//         return;
//     }
//
//     if (paint->getIsStroked() &&
//         paint->getStrokePosition() != StrokePosition::center)
//     {
//         save();
//
//         auto stroke = paint->getStrokeParams();
//         stroke.thickness *= 2.0f;
//         stroke.position = StrokePosition::center;
//
//         if (paint->getFeather() == 0.0f)
//         {
//             // Without a feather, we can clip by the stroke, with double its
//             // current thickness, then draw path into it.
//
//             IAABB pixelBounds;
//             clipPathImpl(path,
//                          stroke,
//                          paint->getFeather(),
//                          ForceClosed::yes,
//                          &pixelBounds);
//
//             // Make a version of the paint that is the same as the current one,
//             // except as a fill instead of stroke.
//             auto fillPaint = paint->clone();
//             fillPaint->style(RenderPaintStyle::fill);
//
//             if (paint->getStrokePosition() == StrokePosition::inside)
//             {
//                 drawPath(renderPath, fillPaint.get());
//             }
//             else
//             {
//                 assert(paint->getStrokePosition() == StrokePosition::outside);
//
//                 // For outside strokes we need to fill the *inverse* of the
//                 // path.
//                 auto fillPath =
//                     invertClockwisePath(path,
//                                         path->getFillRule(),
//                                         m_renderStateStack.back().matrix,
//                                         pixelBounds);
//                 drawPath(fillPath.get(), fillPaint.get());
//             }
//         }
//         else
//         {
//             // For a feathered stroke we need to invert this: clip by the path
//             // (inverted for outer), then draw the (feathered) stroke
//
//             // TODO: A possible optimization here when we have stencil is to
//             // start with drawing the stroke, expanded by the feather amount (as
//             // thickness) into stencil. For large paths this would eliminate a
//             // lot of fill rate through the middle.
//             if (paint->getStrokePosition() == StrokePosition::inside)
//             {
//                 clipPathImpl(path);
//             }
//             else
//             {
//                 auto strokeBounds =
//                     path->calculatePixelBounds(m_renderStateStack.back().matrix,
//                                                stroke,
//                                                paint->getFeather());
//                 auto clip =
//                     invertClockwisePath(path,
//                                         path->getFillRule(),
//                                         m_renderStateStack.back().matrix,
//                                         strokeBounds);
//                 clipPathImpl(clip.get());
//             }
//
//             // Make a paint that has a centered stroke that's twice as thick,
//             // and force it to draw the stroke as closed.
//             auto thickenedCenteredStrokePaint = paint->clone();
//             thickenedCenteredStrokePaint->stroke(stroke);
//             thickenedCenteredStrokePaint->forceClosed(true);
//             drawPath(path, thickenedCenteredStrokePaint.get());
//         }
//         restore();
//         return;
//     }
//
//     Mat2D imageMatrix;
//     Mat2D* imageMatrixPtr = nullptr;
//     if (paint->getImageTexture() != nullptr)
//     {
//         if (!m_context->frameSupportsImagePaintForPaths())
//         {
//             // If we don't have image paint support we need to do this using
//             // ImageRect (which can do all of the drawing of image +
//             // color/gradient), clipped to the current path.
//             save();
//
//             AABB bounds;
//             if (!IsAABB(path->getRawPath(), &bounds) || paint->getIsStroked() ||
//                 paint->getFeather() != 0.0f)
//             {
//                 // If this is not an AABB directly we need to get the actual
//                 // bounds and then clip against the path.
//                 bounds = path->getBounds();
//
//                 std::optional<StrokeParams> stroke;
//                 if (paint->getIsStroked())
//                 {
//                     // We should only be here with centered strokes, since
//                     // inner/outer strokes are handled above (with an early
//                     // return)
//                     assert(paint->getStrokePosition() ==
//                            StrokePosition::center);
//                     stroke = {
//                         .thickness = paint->getThickness(),
//                         .join = paint->getJoin(),
//                         .cap = paint->getCap(),
//                     };
//                 }
//
//                 float outset =
//                     RiveRenderPath::calculateBoundsOutset(stroke,
//                                                           paint->getFeather());
//                 bounds = bounds.outset(outset, outset);
//                 clipPathImpl(path, stroke, paint->getFeather());
//             }
//
//             // TODO: Multiply the paint's gradient matrix with this once it
//             // exists
//             const auto gradientMatrix = m_renderStateStack.back().matrix;
//
//             // ImageRectDraw draws as a unit square with upper-left corner of 0,
//             // 0 so we need to adjust our transform to set that up.
//             Mat2D adjust = Mat2D::fromScaleAndTranslation(bounds.width(),
//                                                           bounds.height(),
//                                                           bounds.left(),
//                                                           bounds.top());
//             transform(adjust);
//
//             const auto& m = m_renderStateStack.back().matrix;
//
//             // The image matrix needs to map from the desired image space to the
//             // "box space" (where the upper-left and lower-right coordinates are
//             // (0, 0) and (1, 1) respectively). This is effectively the inverse
//             // of undoing the adjust matrix then applying the paint's
//             // imageMatrix, which becomes the following:
//             const auto imageMatrix =
//                 paint->getImageTransform().invertOrIdentity() * adjust;
//
//             ColorInt paintColor = paint->getColor();
//             if (paint->getGradient() != nullptr)
//             {
//                 // Paints with gradients have no color data so use solid white.
//                 paintColor = 0xFFFFFFFF;
//             }
//
//             clipAndPushDraw(
//                 gpu::DrawUniquePtr(m_context->make<gpu::ImageRectDraw>(
//                     m_context,
//                     m.mapBoundingBox(AABB{0, 0, 1, 1}).roundOut(),
//                     m,
//                     paint->getBlendMode(),
//                     paint->getAdditiveness(),
//                     ref_rcp(paint->getImageTexture()),
//                     ref_rcp(paint->getGradient()),
//                     paint->getImageSampler(),
//                     colorModulateOpacity(
//                         paintColor,
//                         m_renderStateStack.back().modulatedOpacity),
//                     imageMatrix,
//                     gradientMatrix)));
//
//             restore();
//             return;
//         }
//
//         imageMatrix =
//             m_renderStateStack.back().matrix * paint->getImageTransform();
//         imageMatrixPtr = &imageMatrix;
//     }
//
//     if (paint->getFeather() != 0 && !paint->getIsStroked())
//     {
//         if (path->getFillRule() != FillRule::clockwise &&
//             !m_context->frameDescriptor().clockwiseFillOverride)
//         {
//             // Don't draw feathered fills that aren't clockwise.
//             return;
//         }
//         float matrixMaxScale = m_renderStateStack.back().matrix.findMaxScale();
//         if (paint->getFeather() * matrixMaxScale > 1)
//         {
//             clipAndPushDraw(gpu::PathDraw::Make(
//                 m_context,
//                 m_renderStateStack.back().matrix,
//                 imageMatrixPtr,
//                 path->makeSoftenedCopyForFeathering(paint->getFeather(),
//                                                     matrixMaxScale),
//                 path->getFillRule(),
//                 paint,
//                 m_renderStateStack.back().modulatedOpacity));
//             return;
//         }
//     }
//
//     clipAndPushDraw(
//         gpu::PathDraw::Make(m_context,
//                             m_renderStateStack.back().matrix,
//                             imageMatrixPtr,
//                             ref_rcp(path),
//                             path->getFillRule(),
//                             paint,
//                             m_renderStateStack.back().modulatedOpacity));
// }
//
// void RiveRenderer::clipPath(RenderPath* renderPath)
// {
//     RIVE_PROF_SCOPE_L(2)
//     LITE_RTTI_CAST_OR_RETURN(path, RiveRenderPath*, renderPath);
//
//     if (m_renderStateStack.back().overallClipPixelBounds.empty())
//     {
//         return;
//     }
//
//     if (path->getRawPath().empty())
//     {
//         m_renderStateStack.back().overallClipPixelBounds = {};
//         return;
//     }
//
//     // First try to handle axis-aligned rectangles using the "ENABLE_CLIP_RECT"
//     // shader feature. Multiple axis-aligned rectangles can be intersected into
//     // a single rectangle if their matrices are compatible.
//     AABB clipRectCandidate;
//     if (m_context->frameSupportsClipRects() &&
//         IsAABB(path->getRawPath(), &clipRectCandidate))
//     {
//         clipRectImpl(clipRectCandidate, path);
//     }
//     else
//     {
//         clipPathImpl(path);
//     }
// }
//
// void RiveRenderer::clipStroke(RenderPath* renderPath,
//                               const StrokeParams& params)
// {
//     RIVE_PROF_SCOPE_L(2)
//     LITE_RTTI_CAST_OR_RETURN(path, RiveRenderPath*, renderPath);
//
//     if (m_renderStateStack.back().overallClipPixelBounds.empty())
//     {
//         return;
//     }
//
//     if (path->getRawPath().empty())
//     {
//         m_renderStateStack.back().overallClipPixelBounds = {};
//         return;
//     }
//
//     // For centered strokes we can just clip against the path.
//     clipPathImpl(path, params);
// }
//
// // Finds a new rect, if such a rect exists, such that:
// //
// //     currentMatrix * rect == newMatrix * newRect
// //
// // Returns true if *rect was replaced with newRect.
// static bool transform_rect_to_new_space(AABB* rect,
//                                         const Mat2D& currentMatrix,
//                                         const Mat2D& newMatrix)
// {
//     if (currentMatrix == newMatrix)
//     {
//         return true;
//     }
//     Mat2D currentToNew;
//     if (!newMatrix.invert(&currentToNew))
//     {
//         return false;
//     }
//     currentToNew = currentToNew * currentMatrix;
//     float maxSkew = fmaxf(fabsf(currentToNew.xy()), fabsf(currentToNew.yx()));
//     float maxScale = fmaxf(fabsf(currentToNew.xx()), fabsf(currentToNew.yy()));
//     if (maxSkew > math::EPSILON && maxScale > math::EPSILON)
//     {
//         // Transforming this rect to the new view matrix would turn it into
//         // something that isn't a rect.
//         return false;
//     }
//     Vec2D pts[2] = {{rect->left(), rect->top()},
//                     {rect->right(), rect->bottom()}};
//     currentToNew.mapPoints(pts, pts, 2);
//     float4 p = simd::load4f(pts);
//     float2 topLeft = simd::min(p.xy, p.zw);
//     float2 botRight = simd::max(p.xy, p.zw);
//     *rect = {topLeft.x, topLeft.y, botRight.x, botRight.y};
//     return true;
// }
//
// void RiveRenderer::clipRectImpl(AABB rect, const RiveRenderPath* originalPath)
// {
//     RIVE_PROF_SCOPE_L(3)
//
//     auto& renderState = m_renderStateStack.back();
//     bool hasClipRect = renderState.clipRectInverseMatrix != nullptr;
//     if (rect.isEmptyOrNaN())
//     {
//         renderState.overallClipPixelBounds = {};
//         return;
//     }
//
//     // If there already is a clipRect, we can only accept another one by
//     // intersecting it with the existing one. This means the new rect must be
//     // axis-aligned with the existing clipRect.
//     if (hasClipRect && !transform_rect_to_new_space(&rect,
//                                                     renderState.matrix,
//                                                     renderState.clipRectMatrix))
//     {
//         // 'rect' is not axis-aligned with the existing clipRect. Fall back to
//         // clipPath.
//         clipPathImpl(originalPath);
//         return;
//     }
//
//     if (!hasClipRect)
//     {
//         // There wasn't an existing clipRect. This is the one!
//         renderState.clipRect = rect;
//         renderState.clipRectMatrix = renderState.matrix;
//     }
//     else
//     {
//         // Both rects are in the same space now. Intersect the two
//         // geometrically.
//         float4 a = simd::load4f(&renderState.clipRect);
//         float4 b = simd::load4f(&rect);
//         float4 intersection =
//             simd::join(simd::max(a.xy, b.xy), simd::min(a.zw, b.zw));
//         simd::store(&renderState.clipRect, intersection);
//     }
//
//     // Grab the pixel bounds of the new combined (intersected) clip rect
//     renderState.clipRectPixelBounds =
//         renderState.clipRectMatrix.mapBoundingBox(renderState.clipRect)
//             .roundOut();
//
//     renderState.overallClipPixelBounds =
//         renderState.overallClipPixelBounds.intersect(
//             renderState.clipRectPixelBounds);
//
//     renderState.clipRectInverseMatrix =
//         m_context->make<gpu::ClipRectInverseMatrix>(renderState.clipRectMatrix,
//                                                     renderState.clipRect);
// }
//
// void RiveRenderer::clipPathImpl(const RiveRenderPath* path,
//                                 std::optional<StrokeParams> stroke,
//                                 float feather,
//                                 ForceClosed forceClosed,
//                                 IAABB* boundsOut)
// {
//     RIVE_PROF_SCOPE_L(3)
//     auto& renderState = m_renderStateStack.back();
//     if (path->getBounds().isEmptyOrNaN())
//     {
//         if (boundsOut != nullptr)
//         {
//             *boundsOut = IAABB{};
//         }
//
//         renderState.overallClipPixelBounds = {};
//         return;
//     }
//
//     if (stroke.has_value() && stroke->position != StrokePosition::center)
//     {
//         // To handle an inner or outer stroke it's actually two clips: we need
//         // to clip by the stroke then *additionally* the path by itself (which
//         // needs to be inverted for outside strokes)
//         auto clipStroke = *stroke;
//         clipStroke.thickness *= 2.0f;
//         clipStroke.position = StrokePosition::center;
//         IAABB outerBounds;
//         clipPathImpl(path, clipStroke, 0.0f, ForceClosed::yes, &outerBounds);
//
//         if (boundsOut != nullptr)
//         {
//             *boundsOut = outerBounds;
//         }
//
//         if (stroke->position == StrokePosition::inside)
//         {
//             clipPathImpl(path);
//         }
//         else
//         {
//             // TODO: There's an optimization that could be done here in some
//             // render modes where instead of inverting the path we could instead
//             // render them "subtractively" (in depthStencil this would be
//             // rendering with a "clear the upper bit" flag)
//             assert(stroke->position == StrokePosition::outside);
//             auto inverted =
//                 invertClockwisePath(path,
//                                     path->getFillRule(),
//                                     m_renderStateStack.back().matrix,
//                                     outerBounds);
//             clipPath(inverted.get());
//         }
//
//         return;
//     }
//
//     // Only write a new clip element if this path isn't already on the stack
//     // from before. e.g.:
//     //
//     //     clipPath(samePath);
//     //     restore();
//     //     save();
//     //     clipPath(samePath); // <-- reuse the ClipElement (and clipID!)
//     //     already in m_clipStack.
//     //
//     const size_t clipStackHeight = renderState.clipStackHeight;
//     assert(m_clipStack.size() >= clipStackHeight);
//     if (m_clipStack.size() == clipStackHeight ||
//         !m_clipStack[clipStackHeight].isEquivalent(renderState.matrix,
//                                                    path,
//                                                    stroke,
//                                                    feather,
//                                                    bool(forceClosed)))
//     {
//         // Calculate the pixel bounds for this clip path before we push it into
//         // the stack to ensure that we even need to do so
//         const auto pixelBounds =
//             path->calculatePixelBounds(renderState.matrix, stroke, feather);
//         renderState.overallClipPixelBounds =
//             renderState.overallClipPixelBounds.intersect(pixelBounds);
//
//         if (boundsOut != nullptr)
//         {
//             *boundsOut = pixelBounds;
//         }
//         if (renderState.overallClipPixelBounds.empty())
//         {
//             // Nothing can draw under this, so no need to add to the stack.
//             return;
//         }
//
//         m_clipStack.resize(clipStackHeight);
//         m_clipStack.emplace_back(renderState.matrix,
//                                  path,
//                                  path->getFillRule(),
//                                  pixelBounds,
//                                  stroke,
//                                  feather,
//                                  bool(forceClosed));
//     }
//     else
//     {
//         if (boundsOut != nullptr)
//         {
//             *boundsOut = m_clipStack[clipStackHeight].pixelBounds;
//         }
//
//         // We are going to reuse the element that is already in the clip stack,
//         // but need to re-update the overall clip pixel bounds.
//         renderState.overallClipPixelBounds =
//             renderState.overallClipPixelBounds.intersect(
//                 m_clipStack[clipStackHeight].pixelBounds);
//
//         if (renderState.overallClipPixelBounds.empty())
//         {
//             // Nothing can draw under this, so no need to increment the stack
//             // height.
//             return;
//         }
//     }
//
//     renderState.clipStackHeight = clipStackHeight + 1;
// }
//
// void RiveRenderer::drawImage(const RenderImage* renderImage,
//                              ImageSampler imageSampler,
//                              BlendMode blendMode,
//                              float opacity)
// {
//     drawImage(renderImage, imageSampler, blendMode, opacity, 0);
// }
//
// void RiveRenderer::drawImage(const RenderImage* renderImage,
//                              ImageSampler imageSampler,
//                              BlendMode blendMode,
//                              float opacity,
//                              float additiveness)
// {
//     RIVE_PROF_SCOPE_L(2)
//     LITE_RTTI_CAST_OR_RETURN(image, const RiveRenderImage*, renderImage);
//
//     rcp<gpu::Texture> imageTexture = image->refTexture();
//     if (imageTexture == nullptr)
//     {
//         // imageTexture may be null if the backend uses a custom factory and/or
//         // updates out-of-band assets asynchronously. If there's no texture yet,
//         // just don't draw anything.
//         return;
//     }
//
//     // Apply modulated opacity (clamp to prevent negative values)
//     float finalOpacity =
//         std::max(0.0f, opacity * m_renderStateStack.back().modulatedOpacity);
//
//     // Scale the view matrix so we can draw this image as the rect [0, 0, 1, 1].
//     save();
//     scale(image->width(), image->height());
//
//     if (!m_context->frameSupportsImagePaintForPaths())
//     {
//         // Fall back on ImageRectDraw if the current frame doesn't support
//         // drawing paths with image paints.
//         if (!m_renderStateStack.back().overallClipPixelBounds.empty())
//         {
//             const Mat2D& m = m_renderStateStack.back().matrix;
//             clipAndPushDraw(
//                 gpu::DrawUniquePtr(m_context->make<gpu::ImageRectDraw>(
//                     m_context,
//                     m.mapBoundingBox(AABB{0, 0, 1, 1}).roundOut(),
//                     m,
//                     blendMode,
//                     additiveness,
//                     std::move(imageTexture),
//                     nullptr, // gradient
//                     imageSampler,
//                     colorModulateOpacity(0xFFFFFFFF, finalOpacity),
//                     Mat2D{},    // imageMatrix
//                     Mat2D{}))); // gradientMatrix
//         }
//     }
//     else
//     {
//         // Implement drawImage() as drawPath() with a rectangular path and an
//         // image paint.
//         if (m_unitRectPath == nullptr)
//         {
//             m_unitRectPath = make_rcp<RiveRenderPath>();
//             m_unitRectPath->line({1, 0});
//             m_unitRectPath->line({1, 1});
//             m_unitRectPath->line({0, 1});
//         }
//
//         RiveRenderPaint paint;
//         paint.image(std::move(imageTexture), finalOpacity);
//         paint.blendMode(blendMode);
//         paint.additiveness(additiveness);
//         paint.imageSampler(imageSampler);
//         drawPath(m_unitRectPath.get(), &paint);
//     }
//
//     restore();
// }
//
// void RiveRenderer::drawImageMesh(const RenderImage* renderImage,
//                                  ImageSampler imageSampler,
//                                  rcp<RenderBuffer> vertices_f32,
//                                  rcp<RenderBuffer> uvCoords_f32,
//                                  rcp<RenderBuffer> indices_u16,
//                                  uint32_t vertexCount,
//                                  uint32_t indexCount,
//                                  BlendMode blendMode,
//                                  float opacity)
// {
//     drawImageMesh(renderImage,
//                   imageSampler,
//                   std::move(vertices_f32),
//                   std::move(uvCoords_f32),
//                   std::move(indices_u16),
//                   vertexCount,
//                   indexCount,
//                   blendMode,
//                   opacity,
//                   0);
// }
//
// void RiveRenderer::drawImageMesh(const RenderImage* renderImage,
//                                  ImageSampler imageSampler,
//                                  rcp<RenderBuffer> vertices_f32,
//                                  rcp<RenderBuffer> uvCoords_f32,
//                                  rcp<RenderBuffer> indices_u16,
//                                  uint32_t vertexCount,
//                                  uint32_t indexCount,
//                                  BlendMode blendMode,
//                                  float opacity,
//                                  float additiveness)
// {
//     RIVE_PROF_SCOPE_L(2)
//     LITE_RTTI_CAST_OR_RETURN(image, const RiveRenderImage*, renderImage);
//
//     rcp<gpu::Texture> imageTexture = image->refTexture();
//     if (imageTexture == nullptr)
//     {
//         // imageTexture may be null if the backend uses a custom factory and/or
//         // updates out-of-band assets asynchronously. If there's no texture yet,
//         // just don't draw anything.
//         return;
//     }
//
//     assert(vertices_f32);
//     assert(uvCoords_f32);
//     assert(indices_u16);
//
//     if (m_renderStateStack.back().overallClipPixelBounds.empty())
//     {
//         return;
//     }
//
//     // Apply modulated opacity (clamp to prevent negative values)
//     float finalOpacity =
//         std::max(0.0f, opacity * m_renderStateStack.back().modulatedOpacity);
//
//     clipAndPushDraw(gpu::DrawUniquePtr(
//         m_context->make<gpu::ImageMeshDraw>(gpu::Draw::FULLSCREEN_PIXEL_BOUNDS,
//                                             m_renderStateStack.back().matrix,
//                                             blendMode,
//                                             additiveness,
//                                             std::move(imageTexture),
//                                             imageSampler,
//                                             std::move(vertices_f32),
//                                             std::move(uvCoords_f32),
//                                             std::move(indices_u16),
//                                             indexCount,
//                                             finalOpacity)));
// }
//
// void RiveRenderer::clipAndPushDraw(gpu::DrawUniquePtr draw)
// {
//     RIVE_PROF_SCOPE_L(3)
//     assert(!m_renderStateStack.back().overallClipPixelBounds.empty());
//     if (draw.get() == nullptr)
//     {
//         return;
//     }
//     if (m_context->isOutsideCurrentFrame(draw->pixelBounds()))
//     {
//         return;
//     }
//
//     // Make two attempts to issue the draw: once on the context as-is and once
//     // with a clean flush.
//     for (int i = 0; i < 2; ++i)
//     {
//         // Always make sure we begin this loop with the internal draw batch
//         // empty, and clear it when we're done.
//         struct AutoResetInternalDrawBatch
//         {
//         public:
//             AutoResetInternalDrawBatch(RiveRenderer* renderer) :
//                 m_renderer(renderer)
//             {
//                 assert(m_renderer->m_internalDrawBatch.empty());
//             }
//             ~AutoResetInternalDrawBatch()
//             {
//                 m_renderer->m_internalDrawBatch.clear();
//             }
//
//         private:
//             RiveRenderer* m_renderer;
//         };
//
//         AutoResetInternalDrawBatch aridb(this);
//
//         auto applyClipResult = applyClip(draw.get());
//         if (applyClipResult == ApplyClipResult::failure)
//         {
//             // There wasn't room in the GPU buffers for this path draw. Flush
//             // and try again.
//             m_context->logicalFlush();
//             continue;
//         }
//         else if (applyClipResult == ApplyClipResult::fullyClipped)
//         {
//             return;
//         }
//
//         m_internalDrawBatch.push_back(std::move(draw));
//         if (!m_context->pushDraws(m_internalDrawBatch.data(),
//                                   m_internalDrawBatch.size()))
//         {
//             // There wasn't room in the GPU buffers for this path draw. Flush
//             // and try again.
//             m_context->logicalFlush();
//             // Reclaim "draw" because we will use it again on the next
//             // iteration.
//             draw = std::move(m_internalDrawBatch.back());
//             assert(draw != nullptr);
//             m_internalDrawBatch.pop_back();
//             continue;
//         }
//
//         // Success!
//         return;
//     }
//
//     // We failed to process the draw. Release its refs.
//     fprintf(stderr,
//             "RiveRenderer::clipAndPushDraw failed. The draw and/or clip stack "
//             "are too complex.\n");
// }
//
// // Used by clipping in clockwiseAtomic mode.
// //
// // Returns the inverse of a path, meaning, regions that were filled in the old
// // path are now empty, and empty regions in the old path are now filled.
// //
// // NOTE: A true inverse path would expand infinitely in all directions, but this
// // function limits it by the provided "bounds".
// //
// // NOTE: The returned path is always clockwise, even if the given path was not.
// // If the given path is not clockwise, we attempt to convert it to clockwise
// // based on its dominant winding direction. This may or may not be accurate.
// static rcp<RiveRenderPath> invertClockwisePath(const RiveRenderPath* path,
//                                                FillRule pathFillRule,
//                                                const Mat2D& viewMatrix,
//                                                IAABB bounds)
// {
//     auto inversePath = make_rcp<RiveRenderPath>();
//     inversePath->fillRule(FillRule::clockwise);
//     Mat2D viewInverseMatrix;
//     if (viewMatrix.invert(&viewInverseMatrix))
//     {
//         // Add the pre-viewMatrix "bounds" rect to the new path.
//         std::array<Vec2D, 4> boundsVertices = {
//             Vec2D(bounds.left, bounds.top),
//             Vec2D(bounds.right, bounds.top),
//             Vec2D(bounds.right, bounds.bottom),
//             Vec2D(bounds.left, bounds.bottom),
//         };
//         viewInverseMatrix.mapPoints(boundsVertices.data(),
//                                     boundsVertices.data(),
//                                     4);
//         inversePath->move(boundsVertices[0]);
//         if (const float viewMatrixDeterminant =
//                 viewMatrix[0] * viewMatrix[3] - viewMatrix[2] * viewMatrix[1];
//             viewMatrixDeterminant >= 0)
//         {
//             inversePath->line(boundsVertices[1]);
//             inversePath->line(boundsVertices[2]);
//             inversePath->line(boundsVertices[3]);
//         }
//         else
//         {
//             inversePath->line(boundsVertices[3]);
//             inversePath->line(boundsVertices[2]);
//             inversePath->line(boundsVertices[1]);
//         }
//         // Subtract the given path out of the bounds rect.
//         if (pathFillRule == FillRule::clockwise || path->getCoarseArea() >= 0)
//         {
//             inversePath->addRenderPathBackwards(path, Mat2D());
//         }
//         else
//         {
//             inversePath->addRenderPath(path, Mat2D());
//         }
//     }
//     return inversePath;
// }
//
// RiveRenderer::ApplyClipResult RiveRenderer::applyClip(gpu::Draw* draw)
// {
//     RIVE_PROF_SCOPE_L(3)
//     auto& renderState = m_renderStateStack.back();
//
//     draw->setClipRect(renderState.clipRectInverseMatrix,
//                       renderState.overallClipPixelBounds);
//
//     if (draw->clippedPixelBounds().empty() ||
//         m_context->isOutsideCurrentFrame(draw->clippedPixelBounds()))
//     {
//         // Either this draw is outside of the current frame (in which case it's
//         // not visible) or it was completely clipped by the current overall clip
//         // bounds.
//         return ApplyClipResult::fullyClipped;
//     }
//
//     const size_t clipStackHeight = renderState.clipStackHeight;
//     if (clipStackHeight == 0)
//     {
//         assert(draw->clipID() == 0);
//         return ApplyClipResult::success;
//     }
//
//     // Find which clip element in the stack (if any) is currently rendered to
//     // the clip buffer.
//     size_t clipIdxCurrentlyInClipBuffer = -1; // i.e., "none".
//     if (m_context->getClipContentID() != 0)
//     {
//         for (size_t i = clipStackHeight - 1; i != -1; --i)
//         {
//             if (m_clipStack[i].clipID == m_context->getClipContentID())
//             {
//                 clipIdxCurrentlyInClipBuffer = i;
//                 break;
//             }
//         }
//     }
//
//     // Draw the necessary updates to the clip buffer (i.e., draw every clip
//     // element after clipIdxCurrentlyInClipBuffer).
//     uint32_t parentClipID =
//         clipIdxCurrentlyInClipBuffer == -1
//             ? 0 // The next clip to be drawn is not nested.
//             : m_clipStack[clipIdxCurrentlyInClipBuffer].clipID;
//     if (m_context->frameInterlockMode() ==
//             gpu::InterlockMode::clockwiseAtomic ||
//         m_context->frameInterlockMode() == gpu::InterlockMode::depthStencil)
//     {
//         if (parentClipID == 0 && m_context->getClipContentID() != 0)
//         {
//             // Time for a new stencil clip! Erase the clip currently in the
//             // stencil buffer before we draw the new one.
//             auto stencilClipClear =
//                 gpu::DrawUniquePtr(m_context->make<gpu::ClipReset>(
//                     m_context,
//                     m_context->getClipContentID(),
//                     gpu::DrawContents::none,
//                     gpu::ClipReset::ResetAction::clearPreviousClip));
//             if (!m_context->isOutsideCurrentFrame(
//                     stencilClipClear->pixelBounds()))
//             {
//                 m_internalDrawBatch.push_back(std::move(stencilClipClear));
//             }
//         }
//     }
//
//     for (size_t i = clipIdxCurrentlyInClipBuffer + 1; i < clipStackHeight; ++i)
//     {
//         ClipElement& clip = m_clipStack[i];
//         assert(clip.pathBounds == clip.path->getBounds());
//
//         IAABB clipDrawBounds;
//         RiveRenderPaint clipUpdatePaint;
//         clipUpdatePaint.clipUpdate(
//             /*clip THIS clipDraw against:*/ parentClipID);
//         clipUpdatePaint.feather(clip.feather);
//         if (clip.stroke.has_value())
//         {
//             clipUpdatePaint.stroke(*clip.stroke);
//         }
//
//         clipUpdatePaint.forceClosed(clip.forceClosed);
//
//         rcp clipPath = clip.path;
//         FillRule clipFillRule = clip.fillRule;
//         std::optional pixelBounds = clip.pixelBounds;
//
//         if (m_context->frameInterlockMode() ==
//                 gpu::InterlockMode::clockwiseAtomic &&
//             parentClipID != 0)
//         {
//             // clockwiseAtomic implements nested clips by erasing the inverse
//             // of the inner path from the outer clip.
//             clipPath = invertClockwisePath(
//                 clipPath.get(),
//                 clipFillRule,
//                 clip.matrix,
//                 m_context->getClipContentBounds(parentClipID));
//             clipFillRule = FillRule::clockwise;
//
//             // Clear this because the inverted path has different pixel bounds
//             // (as it now contains the clip content bounds as a box around the
//             // path)
//             pixelBounds = std::nullopt;
//         }
//
//         gpu::DrawUniquePtr clipDraw =
//             gpu::PathDraw::Make(m_context,
//                                 clip.matrix,
//                                 nullptr, // imageMatrix, unneeded for clips
//                                 std::move(clipPath),
//                                 clipFillRule,
//                                 &clipUpdatePaint,
//                                 1.0f, // no opacity modulation for clips
//                                 pixelBounds);
//
//         // We have already validated that the clip path is within the screen
//         //  bounds, so this should never return null (which is the "this is
//         //  offscreen" result).
//         assert(clipDraw != nullptr);
//
//         clipDrawBounds = clipDraw->pixelBounds();
//
//         // Generate a new clipID every time we (re-)render an element to the
//         // clip buffer. (Each embodiment of the element needs its own
//         // separate readBounds.)
//         {
//             // if we have a parent, use its current adjusted write bounds as its
//             // outer bounds, otherwise limit it to the screen area.
//             // TODO: This should take into account any clip rect that might be
//             // applied.
//             const auto outerBounds =
//                 (parentClipID != 0)
//                     ? m_context->getTightenedClipBounds(parentClipID)
//                     : AABBu16::MakeWH(
//                           m_context->frameDescriptor().renderTargetWidth,
//                           m_context->frameDescriptor().renderTargetHeight);
//
//             // Trim the draw bounds to the outer bounds as the initial minimal
//             // clip bounds (we shouldn't need to write to or read from anywhere
//             // that is outside of the screen or a parent clip's box, if one
//             // exists).
//             const auto tightenedBounds = outerBounds.intersect(clipDrawBounds);
//
//             // If there is a parent clip, the next element up the clip stack
//             // should have its ID.
//             assert(parentClipID == 0 ||
//                    (i != 0 && m_clipStack[i - 1].clipID == parentClipID));
//
//             clip.clipID = m_context->generateClipID(clipDrawBounds,
//                                                     parentClipID,
//                                                     tightenedBounds);
//         }
//         assert(clip.clipID != m_context->getClipContentID());
//         if (clip.clipID == 0)
//         {
//             return ApplyClipResult::failure; // The context is out of
//                                              // clipIDs. We will flush and
//                                              // try again.
//         }
//         clipDraw->setClipID(clip.clipID);
//
//         gpu::DrawContents clipDrawContents = clipDraw->drawContents();
//         if (!m_context->isOutsideCurrentFrame(clipDrawBounds))
//         {
//             m_internalDrawBatch.push_back(std::move(clipDraw));
//         }
//
//         if (parentClipID != 0)
//         {
//             if (m_context->frameInterlockMode() ==
//                 gpu::InterlockMode::depthStencil)
//             {
//                 // When drawing nested stencil clips, we need to intersect them,
//                 // which involves erasing the region of the current clip in the
//                 // stencil buffer that is outside the the one we just drew.
//                 auto stencilClipIntersect =
//                     gpu::DrawUniquePtr(m_context->make<gpu::ClipReset>(
//                         m_context,
//                         parentClipID,
//                         clipDrawContents,
//                         gpu::ClipReset::ResetAction::intersectPreviousClip));
//                 if (!m_context->isOutsideCurrentFrame(
//                         stencilClipIntersect->pixelBounds()))
//                 {
//                     m_internalDrawBatch.push_back(
//                         std::move(stencilClipIntersect));
//                 }
//             }
//         }
//
//         parentClipID = clip.clipID; // Nest the next clip (if any) inside the
//                                     // one we just rendered.
//     }
//
//     assert(parentClipID == m_clipStack[clipStackHeight - 1].clipID);
//     draw->setClipID(parentClipID);
//     m_context->setClipContentID(parentClipID);
//
//     return ApplyClipResult::success;
// }
// } // namespace rive

#![allow(dead_code)]
#![allow(non_camel_case_types)]
#![allow(non_snake_case)]
use super::rive_render_path_hpp::RiveRenderPath;
use crate::mechanical_port::source::include::rive::refcnt_hpp::{make_rcp, rcp, ref_rcp};
use crate::mechanical_port::source::include::rive::renderer_hpp::{
    RenderBuffer, RenderImage, RenderPaint, RenderPaintContract, RenderPath, RendererContract,
};
use crate::mechanical_port::source::include::rive::shapes::paint::image_sampler_hpp::ImageSampler;
use crate::mechanical_port::source::renderer::include::rive::renderer::draw_hpp::FULLSCREEN_PIXEL_BOUNDS;
use crate::mechanical_port::source::renderer::include::rive::renderer::draw_hpp::RiveRenderPaintContract;
use crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::{
    AABBu16, DrawUniquePtr, RenderContext,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::rive_render_image_hpp::RiveRenderImage;
use crate::mechanical_port::source::renderer::include::rive::renderer::rive_render_paint_hpp::RiveRenderPaint;
use crate::mechanical_port::source::renderer::include::rive::renderer::rive_renderer_hpp::{
    ClipElement, RenderState, RiveRenderer, StrokeParams,
};
use crate::mechanical_port::source::renderer::src::draw_cpp::{
    make_clip_reset_value, make_image_mesh_draw_value, make_image_rect_draw_value,
    make_path_draw_from_source_in_arena,
    make_path_draw_from_source_with_clockwise_override_in_arena, ImageMeshDrawAllocation,
    ImageRectDrawAllocation,
};
use nux_render_api::{
    Aabb, BlendMode, FillRule, Mat2D, RawPath, RenderPaintStyle, RenderPath as ApiRenderPath,
    StrokePosition, Vec2D,
};

mod gpu {
    pub use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::*;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplyClipResult {
    success,
    failure,
    fullyClipped,
}

pub(crate) fn mul(a: Mat2D, b: Mat2D) -> Mat2D {
    let [a0, a1, a2, a3, a4, a5] = a.0;
    let [b0, b1, b2, b3, b4, b5] = b.0;
    Mat2D([
        a0.mul_add(b0, a2 * b1),
        a1.mul_add(b0, a3 * b1),
        a0.mul_add(b2, a2 * b3),
        a1.mul_add(b2, a3 * b3),
        a0.mul_add(b4, a2 * b5) + a4,
        a1.mul_add(b4, a3 * b5) + a5,
    ])
}

fn determinant(m: Mat2D) -> f32 {
    let [a, b, c, d, _, _] = m.0;
    a.mul_add(d, -(c * b))
}

fn invert(m: Mat2D) -> Option<Mat2D> {
    let [a, b, c, d, tx, ty] = m.0;
    let det = determinant(m);
    if det == 0.0 {
        return None;
    }
    let inv = 1.0 / det;
    Some(Mat2D([
        d * inv,
        -b * inv,
        -c * inv,
        a * inv,
        c.mul_add(ty, -(d * tx)) * inv,
        b.mul_add(tx, -(a * ty)) * inv,
    ]))
}

#[cfg(test)]
mod renderer_mat2d_owner_tests {
    use super::{Mat2D, RendererContract, RiveRenderer, determinant, invert, max_scale, mul};

    fn from_bits(bits: [u32; 6]) -> Mat2D {
        Mat2D(bits.map(f32::from_bits))
    }

    fn bits(matrix: Mat2D) -> [u32; 6] {
        matrix.0.map(f32::to_bits)
    }

    #[test]
    fn renderer_inverse_preserves_pinned_finite_cancellation_and_nonfinite_determinants() {
        let cancellation = from_bits([0x26cd_29b3, 0x2533_fdc2, 0xd01a_d4bb, 0xce87_d5a9, 0, 0]);
        assert_eq!(determinant(cancellation).to_bits(), 0xa7ee_c560);
        assert_eq!(
            bits(invert(cancellation).expect("pinned finite determinant is nonzero")),
            [
                0x6611_a2d3,
                0x3cc0_fa97,
                0xe7a6_00cd,
                0xbe5b_f782,
                0x8000_0000,
                0x8000_0000,
            ],
        );

        let max_diagonal = Mat2D([f32::MAX, 0.0, 0.0, f32::MAX, 0.0, 0.0]);
        assert_eq!(determinant(max_diagonal), f32::INFINITY);
        assert_eq!(
            bits(invert(max_diagonal).expect("pinned invert accepts an infinite determinant")),
            [
                0x0000_0000,
                0x8000_0000,
                0x8000_0000,
                0x0000_0000,
                0x0000_0000,
                0x0000_0000,
            ],
        );

        let nan_determinant = Mat2D([f32::NAN, 0.0, 0.0, 1.0, 0.0, 0.0]);
        assert!(invert(nan_determinant).is_some());
    }

    #[test]
    fn renderer_transform_concatenates_with_pinned_mat2d_multiply() {
        let current = from_bits([
            0x9422_bf8a,
            0x9788_280a,
            0xd2ec_7e6e,
            0x4d52_6674,
            0xe887_c79b,
            0x4bce_95e3,
        ]);
        let next = from_bits([
            0xb12b_6d28,
            0x2f8c_b036,
            0xdeb1_8044,
            0x4f30_2db7,
            0x155f_c859,
            0x4858_db48,
        ]);
        let expected = [
            0xc301_f7ed,
            0x3d67_41b5,
            0xe2a2_c127,
            0x5d10_cc02,
            0xe887_c79b,
            0x5632_3ab1,
        ];
        assert_eq!(bits(mul(current, next)), expected);

        // This consumer is the mechanically translated
        // `RiveRenderer::transform`, not a parallel test-only calculation.
        let mut renderer = unsafe { RiveRenderer::new(core::ptr::null_mut()) };
        renderer.current_state_mut().matrix = current;
        RendererContract::transform(&mut renderer, &next);
        assert_eq!(bits(renderer.current_state().matrix), expected);
    }

    #[test]
    fn feather_path_uses_pinned_find_max_scale_bits() {
        let matrix = from_bits([0xc32d_8148, 0xc2d1_a0c5, 0x42d9_3be7, 0x4345_c7ae, 0, 0]);
        let matrix_max_scale = max_scale(matrix);
        assert_eq!(matrix_max_scale.to_bits(), 0x4392_8724);
        assert!(100.0 * matrix_max_scale > 1.0);
    }
}
fn max_scale(m: Mat2D) -> f32 {
    let [xx, xy, yx, yy, _, _] = m.0;
    if xy == 0.0 && yx == 0.0 {
        let x = xx.abs();
        let y = yy.abs();
        return if x < y { y } else { x };
    }
    let a = xx.mul_add(xx, xy * xy);
    let b = xx.mul_add(yx, yy * xy);
    let c = yx.mul_add(yx, yy * yy);
    let b_squared = b * b;
    let mut result = if b_squared <= MATH_EPSILON * MATH_EPSILON {
        a.max(c)
    } else {
        let a_minus_c = a - c;
        (a + c) * 0.5 + a_minus_c.mul_add(a_minus_c, 4.0 * b_squared).sqrt() * 0.5
    };
    if !result.is_finite() {
        result = 0.0;
    }
    result.max(0.0).sqrt()
}
const MATH_EPSILON: f32 = 1.0 / 4096.0;
#[inline]
unsafe fn arena_own_image_rect(
    context: *mut RenderContext,
    owner: ImageRectDrawAllocation,
) -> DrawUniquePtr {
    unsafe {
        DrawUniquePtr::from_arena(
            (&mut *context).perFrameAllocator(),
            owner,
            ImageRectDrawAllocation::draw_ptr,
        )
    }
}
#[inline]
unsafe fn arena_own_image_mesh(
    context: *mut RenderContext,
    owner: ImageMeshDrawAllocation,
) -> DrawUniquePtr {
    unsafe {
        DrawUniquePtr::from_arena(
            (&mut *context).perFrameAllocator(),
            owner,
            ImageMeshDrawAllocation::draw_ptr,
        )
    }
}
#[inline]
unsafe fn arena_own_clip(
    context: *mut RenderContext,
    owner: crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::ClipReset,
) -> DrawUniquePtr {
    unsafe {
        DrawUniquePtr::from_arena(
            (&mut *context).perFrameAllocator(),
            owner,
            |clip| core::ptr::addr_of_mut!(clip.base),
        )
    }
}
fn invert_clockwise_path(
    path: &RiveRenderPath,
    fill_rule: FillRule,
    matrix: Mat2D,
    bounds: gpu::IAABB,
) -> rcp<RiveRenderPath> {
    let inverse = make_rcp(RiveRenderPath::default);
    let owner = unsafe { &mut *inverse.get() };
    owner.m_fillRule = FillRule::Clockwise;
    if let Some(inv) = invert(matrix) {
        let mut corners = [
            Vec2D::new(bounds.left as f32, bounds.top as f32),
            Vec2D::new(bounds.right as f32, bounds.top as f32),
            Vec2D::new(bounds.right as f32, bounds.bottom as f32),
            Vec2D::new(bounds.left as f32, bounds.bottom as f32),
        ];
        inv.map_points_in_place(&mut corners);
        owner.move_to(corners[0].x, corners[0].y);
        let det = determinant(matrix);
        let order = if det >= 0.0 { [1, 2, 3] } else { [3, 2, 1] };
        for i in order {
            owner.line_to(corners[i].x, corners[i].y);
        }
        if fill_rule == FillRule::Clockwise || path.getCoarseArea() >= 0.0 {
            owner.addRenderPathBackwardsSource(path, Mat2D::IDENTITY)
        } else {
            owner.addRenderPathSource(path, Mat2D::IDENTITY)
        }
    }
    inverse
}

#[cfg(test)]
mod map_points_caller_tests {
    use super::{FillRule, Mat2D, RiveRenderPath, determinant, gpu, invert_clockwise_path};

    #[test]
    fn inverse_clockwise_path_uses_pinned_four_point_in_place_batch() {
        let view_matrix = std::hint::black_box(Mat2D([
            f32::from_bits(0xbf80_0000),
            f32::from_bits(0x8000_0000),
            f32::from_bits(0x0000_0000),
            f32::from_bits(0x337f_fffe),
            f32::from_bits(0x3f00_0000),
            f32::from_bits(0x3f80_0001),
        ]));
        let path = RiveRenderPath::default();
        let inverse = invert_clockwise_path(
            &path,
            FillRule::Clockwise,
            view_matrix,
            gpu::IAABB::new(-1, 1, 16_777_217, 16_777_215),
        );
        let points = unsafe { (&*inverse.get()).getRawPath().points() };

        // The negative determinant orders corner 2 at path point 2. Pinned
        // mapPoints' scale/translation FMLA rounds its y lane to 0x57800000;
        // the former scalar transform_point substitute produced 0x577fffff.
        assert_eq!(points[2].y.to_bits(), 0x5780_0000);
    }

    #[test]
    fn inverse_clockwise_path_uses_pinned_contracted_winding_determinant() {
        let view_matrix =
            Mat2D([0x26cd_29b3, 0x2533_fdc2, 0xd01a_d4bb, 0xce87_d5a9, 0, 0].map(f32::from_bits));
        assert_eq!(determinant(view_matrix).to_bits(), 0xa7ee_c560);

        let path = RiveRenderPath::default();
        let inverse = invert_clockwise_path(
            &path,
            FillRule::Clockwise,
            view_matrix,
            gpu::IAABB::new(-1, -2, 3, 4),
        );
        let points = unsafe { (&*inverse.get()).getRawPath().points() };

        // Pinned determinant is negative, so corner 3 follows corner 0.
        // The former uncontracted determinant rounded to +0 and selected
        // corner 1 (and its inverse rejected this matrix outright).
        assert_eq!(points[1].x.to_bits(), 0xe8aa_8de4);
        assert_eq!(points[1].y.to_bits(), 0xbf61_ff57);
    }
}

fn simd_min(first: f32, second: f32) -> f32 {
    if first.is_nan() {
        second
    } else if second.is_nan() {
        first
    } else if first == 0.0 && second == 0.0 {
        f32::from_bits(first.to_bits() | second.to_bits())
    } else if second < first {
        second
    } else {
        first
    }
}

fn simd_max(first: f32, second: f32) -> f32 {
    if first.is_nan() {
        second
    } else if second.is_nan() {
        first
    } else if first == 0.0 && second == 0.0 {
        f32::from_bits(first.to_bits() & second.to_bits())
    } else if first < second {
        second
    } else {
        first
    }
}

fn transform_rect_to_new_space(rect: &mut Aabb, current_matrix: Mat2D, new_matrix: Mat2D) -> bool {
    if current_matrix == new_matrix {
        return true;
    }
    let Some(mut current_to_new) = invert(new_matrix) else {
        return false;
    };
    current_to_new = mul(current_to_new, current_matrix);
    let max_skew = current_to_new.0[2].abs().max(current_to_new.0[1].abs());
    let max_scale = current_to_new.0[0].abs().max(current_to_new.0[3].abs());
    if max_skew > MATH_EPSILON && max_scale > MATH_EPSILON {
        return false;
    }
    let mut points = [
        Vec2D::new(rect.min_x, rect.min_y),
        Vec2D::new(rect.max_x, rect.max_y),
    ];
    current_to_new.map_points_in_place(&mut points);
    *rect = Aabb::new(
        simd_min(points[0].x, points[1].x),
        simd_min(points[0].y, points[1].y),
        simd_max(points[0].x, points[1].x),
        simd_max(points[0].y, points[1].y),
    );
    true
}

#[cfg(test)]
mod transform_rect_to_new_space_tests {
    use super::{Aabb, Mat2D, transform_rect_to_new_space};

    #[test]
    fn tiny_skew_maps_only_the_pinned_diagonal_points() {
        let mut rect = Aabb::new(0.0, 0.0, 1.0, 1.0);
        let admitted_tiny_skew = Mat2D([1.0, 0.0, -0.00001, 1.0, 0.0, 0.0]);
        assert!(transform_rect_to_new_space(
            &mut rect,
            admitted_tiny_skew,
            Mat2D::IDENTITY,
        ));
        assert_eq!(
            [
                rect.min_x.to_bits(),
                rect.min_y.to_bits(),
                rect.max_x.to_bits(),
                rect.max_y.to_bits(),
            ],
            [0x0000_0000, 0x0000_0000, 0x3f7f_ff58, 0x3f80_0000],
        );

        let four_corner_substitute = admitted_tiny_skew.map_bounds(Aabb::new(0.0, 0.0, 1.0, 1.0));
        assert_eq!(four_corner_substitute.min_x.to_bits(), 0xb727_c5ac);
        assert_ne!(rect, four_corner_substitute);
    }

    #[test]
    fn finite_clip_rect_uses_pinned_inverse_and_composition_bits() {
        let current_matrix = Mat2D(
            [
                0x9422_bf8a,
                0x9788_280a,
                0xd2ec_7e6e,
                0x4d52_6674,
                0xe887_c79b,
                0x4bce_95e3,
            ]
            .map(f32::from_bits),
        );
        let new_matrix = Mat2D(
            [
                0xb12b_6d28,
                0x2f8c_b036,
                0xdeb1_8044,
                0x4f30_2db7,
                0x155f_c859,
                0x4858_db48,
            ]
            .map(f32::from_bits),
        );
        let mut rect = Aabb::new(
            f32::from_bits(0xdaea_f96f),
            f32::from_bits(0xa4ee_fdb1),
            f32::from_bits(0x1c3a_27c6),
            f32::from_bits(0x2b86_6340),
        );
        assert!(transform_rect_to_new_space(
            &mut rect,
            current_matrix,
            new_matrix,
        ));
        assert_eq!(
            [
                rect.min_x.to_bits(),
                rect.min_y.to_bits(),
                rect.max_x.to_bits(),
                rect.max_y.to_bits(),
            ],
            [0xe8f5_3a36, 0x4943_d3df, 0xe8f5_3a36, 0x4943_d3df],
        );
    }
}

impl RiveRenderer {
    pub fn implementation_source_identity() -> &'static str {
        "renderer/src/rive_renderer.cpp@0d8bb5a342f84a53119a6817c46ad1739cb7b696"
    }
    /// Re-materializes per-frame arena `ClipRectInverseMatrix` pointers and
    /// clears stale `clipID`s if `m_context` recycled its per-frame allocator
    /// (for example across a mid-frame screen suspend/resume for an offscreen
    /// `RenderCanvas` pass).
    unsafe fn sync_frame_allocator_epoch(&mut self) {
        if self.m_context.is_null() {
            return;
        }
        let epoch = unsafe { (&*self.m_context).perFrameAllocatorEpoch() };
        if self.m_allocatorEpoch == epoch {
            return;
        }
        self.m_allocatorEpoch = epoch;
        for state in self.m_renderStateStack.iter_mut() {
            if !state.clipRectInverseMatrix.is_null() {
                let fresh_ptr = unsafe {
                    (&mut *self.m_context).make(gpu::ClipRectInverseMatrix::default())
                        as *const gpu::ClipRectInverseMatrix
                };
                unsafe {
                    (&mut *(fresh_ptr as *mut gpu::ClipRectInverseMatrix))
                        .reset(state.clipRectMatrix, state.clipRect);
                }
                state.clipRectInverseMatrix = fresh_ptr;
            }
        }
        for clip in self.m_clipStack.iter_mut() {
            clip.clipID = 0;
            clip.isEmpty = false;
        }
    }
    pub unsafe fn clipRectImplSource(&mut self, mut rect: Aabb, original_path: &RiveRenderPath) {
        unsafe { self.sync_frame_allocator_epoch() };
        let state = self.current_state().clone();
        if rect.is_empty_or_nan() {
            self.current_state_mut().overallClipPixelBounds = gpu::IAABB::default();
            return;
        }
        if !state.clipRectInverseMatrix.is_null() {
            if !transform_rect_to_new_space(&mut rect, state.matrix, state.clipRectMatrix) {
                unsafe { self.clipPathImplSource(original_path, None, 0.0, false, None) };
                return;
            }
        }
        let matrix = if state.clipRectInverseMatrix.is_null() {
            state.matrix
        } else {
            state.clipRectMatrix
        };
        let combined = if state.clipRectInverseMatrix.is_null() {
            rect
        } else {
            Aabb::new(
                state.clipRect.min_x.max(rect.min_x),
                state.clipRect.min_y.max(rect.min_y),
                state.clipRect.max_x.min(rect.max_x),
                state.clipRect.max_y.min(rect.max_y),
            )
        };
        let pixel = matrix.map_bounds(combined).round_out();
        let inverse_ptr = unsafe {
            (&mut *self.m_context).make(gpu::ClipRectInverseMatrix::default())
                as *const gpu::ClipRectInverseMatrix
        };
        unsafe {
            (&mut *(inverse_ptr as *mut gpu::ClipRectInverseMatrix)).reset(matrix, combined);
        }
        let current = self.current_state_mut();
        current.clipRect = combined;
        current.clipRectMatrix = matrix;
        current.clipRectPixelBounds = pixel;
        current.overallClipPixelBounds = current.overallClipPixelBounds.intersect(pixel);
        current.clipRectInverseMatrix = inverse_ptr;
    }
    pub unsafe fn clipPathImplSource(
        &mut self,
        path: &RiveRenderPath,
        stroke: Option<StrokeParams>,
        feather: f32,
        force_closed: bool,
        bounds_out: Option<&mut gpu::IAABB>,
    ) {
        unsafe { self.sync_frame_allocator_epoch() };
        if path.getBounds().is_empty_or_nan() {
            if let Some(bounds) = bounds_out {
                *bounds = gpu::IAABB::default();
            }
            self.current_state_mut().overallClipPixelBounds = gpu::IAABB::default();
            return;
        }
        if let Some(stroke) = stroke.filter(|stroke| stroke.position != StrokePosition::Center) {
            let mut clip_stroke = stroke;
            clip_stroke.thickness *= 2.0;
            clip_stroke.position = StrokePosition::Center;
            let mut outer_bounds = gpu::IAABB::default();
            unsafe {
                self.clipPathImplSource(path, Some(clip_stroke), 0.0, true, Some(&mut outer_bounds))
            };
            if let Some(bounds) = bounds_out {
                *bounds = outer_bounds;
            }
            if stroke.position == StrokePosition::Inside {
                unsafe { self.clipPathImplSource(path, None, 0.0, false, None) };
            } else {
                assert_eq!(stroke.position, StrokePosition::Outside);
                let inverted = invert_clockwise_path(
                    path,
                    path.getFillRule(),
                    self.current_state().matrix,
                    outer_bounds,
                );
                unsafe { self.clipPath(inverted.get().cast::<RenderPath>()) };
            }
            return;
        }
        let state = self.current_state().clone();
        let height = state.clipStackHeight;
        debug_assert!(self.m_clipStack.len() >= height);
        if self.m_clipStack.len() == height
            || !self.m_clipStack[height].isEquivalent(
                state.matrix,
                path,
                stroke,
                feather,
                force_closed,
            )
        {
            let pixel = path.calculatePixelBounds(state.matrix, stroke.as_ref(), feather, false);
            let combined = state.overallClipPixelBounds.intersect(pixel);
            self.current_state_mut().overallClipPixelBounds = combined;
            if let Some(bounds) = bounds_out {
                *bounds = pixel;
            }
            if combined.empty() {
                return;
            }
            self.m_clipStack.truncate(height);
            self.m_clipStack.push(unsafe {
                ClipElement::new(
                    state.matrix,
                    path,
                    path.getFillRule(),
                    pixel,
                    stroke,
                    feather,
                    force_closed,
                )
            });
        } else {
            if self.m_clipStack[height].isEmpty {
                if let Some(bounds) = bounds_out {
                    *bounds = gpu::IAABB::default();
                }
                self.current_state_mut().overallClipPixelBounds = gpu::IAABB::default();
                return;
            }
            if let Some(bounds) = bounds_out {
                *bounds = self.m_clipStack[height].pixelBounds;
            }
            let combined = state
                .overallClipPixelBounds
                .intersect(self.m_clipStack[height].pixelBounds);
            self.current_state_mut().overallClipPixelBounds = combined;
            if combined.empty() {
                return;
            }
        }
        self.current_state_mut().clipStackHeight = height + 1;
    }
    pub fn clipAndPushDrawSource(&mut self, draw: DrawUniquePtr) -> bool {
        self.clip_and_push_draw_inner(draw)
    }

    fn clip_and_push_draw_inner(&mut self, mut draw: DrawUniquePtr) -> bool {
        // Scope guard mirrors source `AutoResetInternalDrawBatch`: always clears
        // partially prepared arena-owned clip batches on every exit or unwind so
        // frame teardown never resets the arena while batch owners remain live.
        struct AutoResetInternalDrawBatch<'a>(&'a mut RiveRenderer);
        impl Drop for AutoResetInternalDrawBatch<'_> {
            fn drop(&mut self) {
                self.0.m_internalDrawBatch.clear();
            }
        }
        let guard = AutoResetInternalDrawBatch(self);
        if draw.0.is_null() {
            return false;
        }
        if unsafe { guard.0.m_context.as_ref() }.map_or(true, |c| {
            c.isOutsideCurrentFrameExecutable(unsafe { &*draw.0 }.pixelBounds())
        }) {
            return false;
        }
        for _attempt in 0..2 {
            // Source AutoResetInternalDrawBatch starts every attempt empty and
            // clears clip updates and partial target pushes on scope exit.
            guard.0.m_internalDrawBatch.clear();
            match unsafe { guard.0.applyClipSource(draw.0) } {
                ApplyClipResult::fullyClipped => {
                    return false;
                }
                ApplyClipResult::failure => {
                    unsafe { &mut *guard.0.m_context }.logicalFlushExecutable();
                }
                ApplyClipResult::success => {
                    guard.0.m_internalDrawBatch.push(draw);
                    let draw_count = guard.0.m_internalDrawBatch.len();
                    let ok = unsafe {
                        (&mut *guard.0.m_context)
                            .pushDrawsExecutable(&mut guard.0.m_internalDrawBatch, draw_count)
                    };
                    if ok {
                        return true;
                    }
                    unsafe { &mut *guard.0.m_context }.logicalFlushExecutable();
                    draw = guard.0.m_internalDrawBatch.pop().unwrap();
                }
            }
            // Source AutoResetInternalDrawBatch clears only after the flush
            // has consumed any clip-update owners from this attempt.
            guard.0.m_internalDrawBatch.clear();
        }
        eprintln!(
            "RiveRenderer::clipAndPushDraw failed. The draw and/or clip stack are too complex."
        );
        false
    }

    /// Pushes an arena-allocated draw and immediately rewinds the bump cursor
    /// back to `mark` if the draw was rejected (e.g. clipped out by an empty
    /// clip path), keeping rejected draws at zero net arena memory growth.
    #[inline]
    unsafe fn clip_and_push_arena_draw(
        &mut self,
        mark: crate::mechanical_port::source::renderer::include::rive::renderer::trivial_block_allocator_hpp::ArenaMark,
        draw: DrawUniquePtr,
    ) {
        if !self.clipAndPushDrawSource(draw) {
            unsafe { (&mut *self.m_context).perFrameAllocator().rewind_to(mark) };
        }
    }
    pub unsafe fn applyClipSource(&mut self, draw: *mut gpu::Draw) -> ApplyClipResult {
        if draw.is_null() {
            return ApplyClipResult::fullyClipped;
        }
        unsafe { self.sync_frame_allocator_epoch() };
        let state = self.current_state().clone();
        unsafe {
            (&mut *draw).setClipRect(state.clipRectInverseMatrix, state.overallClipPixelBounds);
        }
        if unsafe { (&*draw).clippedPixelBounds().empty() }
            || unsafe {
                (&*self.m_context)
                    .isOutsideCurrentFrameExecutable(unsafe { (&*draw).clippedPixelBounds() })
            }
        {
            return ApplyClipResult::fullyClipped;
        }
        let height = state.clipStackHeight;
        if height == 0 {
            return ApplyClipResult::success;
        }
        let current_id = unsafe { (&*self.m_context).getClipContentID() };
        let (mut current, start) = if current_id == 0 {
            (0, 0)
        } else {
            (0..height)
                .rev()
                .find(|i| self.m_clipStack[*i].clipID == current_id)
                .map_or((0, 0), |i| (current_id, i + 1))
        };
        let interlock = unsafe { (&*self.m_context).frameInterlockMode() };
        if (interlock == gpu::InterlockMode::clockwiseAtomic
            || interlock == gpu::InterlockMode::depthStencil)
            && current == 0
            && current_id != 0
        {
            let reset=make_clip_reset_value(*unsafe{(&*self.m_context).getClipContentBounds(current_id)},current_id,gpu::DrawContents::none,crate::mechanical_port::source::renderer::include::rive::renderer::draw_hpp::ClipResetAction::clearPreviousClip);
            if !unsafe { (&*self.m_context).isOutsideCurrentFrameExecutable(reset.pixelBounds()) } {
                self.m_internalDrawBatch.push(unsafe { arena_own_clip(self.m_context, reset) });
            }
        }
        for i in start..height {
            let clip = &mut self.m_clipStack[i];
            let mut paint = RiveRenderPaint::new();
            paint.clipUpdate(current);
            paint.feather(clip.feather);
            if let Some(stroke) = clip.stroke {
                paint.stroke(&stroke);
            }
            paint.forceClosed(clip.forceClosed);
            let Some(mut clip_path) = clip.path.clone() else {
                return ApplyClipResult::failure;
            };
            let mut rule = clip.fillRule;
            let mut bounds = Some(clip.pixelBounds);
            if interlock == gpu::InterlockMode::clockwiseAtomic && current != 0 {
                clip_path = invert_clockwise_path(
                    unsafe { &*clip_path.get() },
                    rule,
                    clip.matrix,
                    *unsafe { (&*self.m_context).getClipContentBounds(current) },
                );
                rule = FillRule::Clockwise;
                bounds = None;
            }
            let ptr = unsafe {
                make_path_draw_from_source_in_arena(
                    &mut *self.m_context,
                    clip.matrix,
                    None,
                    clip_path.clone(),
                    rule,
                    &paint,
                    1.0,
                    0xffff_ffff,
                    bounds,
                )
            };
            let Some(ptr) = ptr else {
                // Bounds were already validated: an empty clip excludes all draws
                // under every active render state sharing this clip entry, as well
                // as future save/restore scopes that reuse this `ClipElement`.
                clip.isEmpty = true;
                for state in self.m_renderStateStack.iter_mut().rev() {
                    if state.clipStackHeight <= i {
                        break;
                    }
                    state.overallClipPixelBounds = gpu::IAABB::default();
                }
                return ApplyClipResult::fullyClipped;
            };
            let draw_bounds = *unsafe { (&*ptr.0).pixelBounds() };
            let outer = if current != 0 {
                *unsafe { (&*self.m_context).getTightenedClipBounds(current) }
            } else {
                AABBu16 {
                    left: 0,
                    top: 0,
                    right: unsafe { (&*self.m_context).frameDescriptor().renderTargetWidth as u16 },
                    bottom: unsafe {
                        (&*self.m_context).frameDescriptor().renderTargetHeight as u16
                    },
                }
            };
            let tightened = outer.intersect(draw_bounds);
            let id = unsafe {
                (&mut *self.m_context).generateClipIDExecutable(draw_bounds, current, tightened)
            };
            if id == 0 {
                return ApplyClipResult::failure;
            }
            clip.clipID = id;
            let contents = unsafe { (&*ptr.0).combinedDrawContents() };
            unsafe {
                (&mut *ptr.0).setClipID(id);
                if !(&*self.m_context).isOutsideCurrentFrameExecutable(&draw_bounds) {
                    self.m_internalDrawBatch.push(ptr);
                }
            }
            if current != 0 && interlock == gpu::InterlockMode::depthStencil {
                let reset_bounds = *unsafe { (&*self.m_context).getClipContentBounds(current) };
                let reset=make_clip_reset_value(reset_bounds,current,contents,crate::mechanical_port::source::renderer::include::rive::renderer::draw_hpp::ClipResetAction::intersectPreviousClip);
                if !unsafe {
                    (&*self.m_context).isOutsideCurrentFrameExecutable(reset.pixelBounds())
                } {
                    self.m_internalDrawBatch.push(unsafe { arena_own_clip(self.m_context, reset) });
                }
            }
            current = id;
        }
        unsafe {
            (&mut *draw).setClipID(current);
            (&mut *self.m_context).setClipContentID(current)
        };
        ApplyClipResult::success
    }
}

impl RendererContract for RiveRenderer {
    unsafe fn applyLayerMask(
        &mut self,
        image: *const crate::mechanical_port::source::include::rive::renderer_hpp::RenderImage,
        sampler: ImageSampler,
        mode: nux_render_api::LayerMaskMode,
    ) {
        if !unsafe { (&*self.m_context).frameSupportsLayerMask() } {
            return;
        }
        if image.is_null() {
            return;
        }
        // The adapter proves the exact image owner before entering this boundary.
        let image = unsafe { &*(image.cast::<RiveRenderImage>()) };
        let texture = image.refTexture();
        if texture.get().is_null() || self.current_state().overallClipPixelBounds.empty() {
            return;
        }
        if self.m_unitRectPath.is_none() {
            *self.m_unitRectPath = Some(make_rcp(RiveRenderPath::default));
            let path = unsafe { &mut *self.m_unitRectPath.as_mut().unwrap().get() };
            path.line_to(1.0, 0.0);
            path.line_to(1.0, 1.0);
            path.line_to(0.0, 1.0);
        }
        self.save();
        self.transform(&Mat2D([
            image.width() as f32,
            0.0,
            0.0,
            image.height() as f32,
            0.0,
            0.0,
        ]));
        let mut paint = RiveRenderPaint::new();
        paint.layerMask(texture, mode);
        paint.imageSampler(sampler);
        let path = unsafe { &*self.m_unitRectPath.as_ref().unwrap().get() };
        unsafe {
            <Self as RendererContract>::drawPath(
                self,
                path.base.base.renderPath_const() as *mut _,
                paint.base_ptr(),
            );
        }
        self.restore();
    }
    unsafe fn drawImageMeshInstanced(
        &mut self,
        image: *const crate::mechanical_port::source::include::rive::renderer_hpp::RenderImage,
        sampler: ImageSampler,
        vertices: rcp<RenderBuffer>,
        uv: rcp<RenderBuffer>,
        indices: rcp<RenderBuffer>,
        _vertex_count: u32,
        index_count: u32,
        instances: Option<&nux_render_api::ImageMeshInstancesHandle>,
    ) {
        if image.is_null() {
            return;
        }
        let image = unsafe { &*(image.cast::<RiveRenderImage>()) };
        let texture = image.refTexture();
        if texture.get().is_null() {
            return;
        }
        debug_assert!(!vertices.get().is_null());
        debug_assert!(!uv.get().is_null());
        debug_assert!(!indices.get().is_null());
        let Some(instances) = instances else { return };
        if instances.borrow().count() == 0
            || self.current_state().overallClipPixelBounds.empty()
            || unsafe {
                (&*self.m_context)
                    .isOutsideCurrentFrameExecutable(&self.current_state().overallClipPixelBounds)
            }
        {
            return;
        }
        let state = self.current_state();
        let matrix = state.matrix;
        let color = state.modulatedColor;
        let opacity = state.modulatedOpacity;
        if unsafe { (&*self.m_context).frameInterlockMode() } == gpu::InterlockMode::atomics {
            let data = instances.borrow();
            for instance in data.instance_data() {
                if self.current_state().overallClipPixelBounds.empty() {
                    break;
                }
                unsafe { self.sync_frame_allocator_epoch() };
                let mark = unsafe { (&mut *self.m_context).perFrameAllocator().mark() };
                let mut draw = unsafe {
                    make_image_mesh_draw_value(
                        FULLSCREEN_PIXEL_BOUNDS,
                        mul(matrix, instance.transform),
                        BlendMode::SrcOver,
                        instance.additiveness,
                        super::draw_cpp::color_modulate(
                            0xffffffff,
                            color,
                            (instance.opacity * opacity).max(0.0),
                        ),
                        rcp::copy_ctor(&texture),
                        sampler,
                        gpu::DrawContents::none,
                        0,
                        None,
                        crate::mechanical_port::source::include::rive::refcnt_hpp::static_rcp_cast(
                            rcp::copy_ctor(&vertices),
                        ),
                        crate::mechanical_port::source::include::rive::refcnt_hpp::static_rcp_cast(
                            rcp::copy_ctor(&uv),
                        ),
                        crate::mechanical_port::source::include::rive::refcnt_hpp::static_rcp_cast(
                            rcp::copy_ctor(&indices),
                        ),
                        index_count,
                    )
                };
                draw.draw.uv_translate = instance.uv_translate;
                draw.draw.uv_scale = instance.uv_scale;
                let ptr = unsafe { arena_own_image_mesh(self.m_context, draw) };
                unsafe { self.clip_and_push_arena_draw(mark, ptr) };
            }
        } else {
            unsafe { self.sync_frame_allocator_epoch() };
            let mark = unsafe { (&mut *self.m_context).perFrameAllocator().mark() };
            let mut draw = unsafe {
                make_image_mesh_draw_value(
                    FULLSCREEN_PIXEL_BOUNDS,
                    matrix,
                    BlendMode::SrcOver,
                    0.0,
                    color,
                    texture,
                    sampler,
                    gpu::DrawContents::none,
                    0,
                    None,
                    crate::mechanical_port::source::include::rive::refcnt_hpp::static_rcp_cast(
                        vertices,
                    ),
                    crate::mechanical_port::source::include::rive::refcnt_hpp::static_rcp_cast(uv),
                    crate::mechanical_port::source::include::rive::refcnt_hpp::static_rcp_cast(
                        indices,
                    ),
                    index_count,
                )
            };
            {
                let data = instances.borrow();
                debug_assert!(!data.is_editing());
                draw.draw.base.resource_counts.imageMeshCount = data.count();
                draw.draw.instances_edit_count = data.edit_count();
            }
            draw.draw.instances = Some(instances.clone());
            draw.draw.modulated_opacity = opacity;
            let ptr = unsafe { arena_own_image_mesh(self.m_context, draw) };
            unsafe { self.clip_and_push_arena_draw(mark, ptr) };
        }
    }
    fn save(&mut self) {
        let copy = *self.current_state();
        self.m_renderStateStack.push(copy);
    }
    fn restore(&mut self) {
        debug_assert!(self.m_renderStateStack.len() > 1);
        debug_assert!(
            self.current_state().clipStackHeight
                >= self.m_renderStateStack[self.m_renderStateStack.len() - 2].clipStackHeight
        );
        self.m_renderStateStack.pop();
    }
    fn transform(&mut self, matrix: &Mat2D) {
        let current = self.current_state().matrix;
        self.current_state_mut().matrix = mul(current, *matrix);
    }
    unsafe fn drawPath(&mut self, path: *mut RenderPath, paint: *mut RenderPaint) {
        if path.is_null() || paint.is_null() {
            return;
        }
        let p = unsafe { &*(path.cast::<RiveRenderPath>()) };
        let q = unsafe { &*(paint.cast::<RiveRenderPaint>()) };
        if p.getRawPath().points().is_empty() {
            return;
        }
        let frame = unsafe { (&*self.m_context).frameDescriptor() };
        if q.getIsStroked() && frame.strokesDisabled {
            return;
        }
        if !q.getIsStroked() && frame.fillsDisabled {
            return;
        }
        if q.getIsStroked() && !(q.getThickness() > 0.0)
            || !(q.getFeather() >= 0.0)
            || self.current_state().overallClipPixelBounds.empty()
        {
            return;
        }
        if q.getIsStroked() && q.getStrokePosition() != StrokePosition::Center {
            self.save();
            let mut stroke = q.getStrokeParams();
            stroke.thickness *= 2.0;
            stroke.position = StrokePosition::Center;
            if q.getFeather() == 0.0 {
                let mut pixel_bounds = gpu::IAABB::default();
                unsafe {
                    self.clipPathImplSource(
                        p,
                        Some(stroke),
                        q.getFeather(),
                        true,
                        Some(&mut pixel_bounds),
                    )
                };
                let fill_paint = q.clone();
                unsafe { (&mut *fill_paint.get()).style(RenderPaintStyle::Fill) };
                if q.getStrokePosition() == StrokePosition::Inside {
                    unsafe { self.drawPath(path, fill_paint.get().cast::<RenderPaint>()) };
                } else {
                    assert_eq!(q.getStrokePosition(), StrokePosition::Outside);
                    if unsafe { (&*self.m_context).frameInterlockMode() }
                        != gpu::InterlockMode::depthStencil
                    {
                        unsafe { (&mut *fill_paint.get()).additionalOutset(1.0) };
                    }
                    let fill_path = invert_clockwise_path(
                        p,
                        p.getFillRule(),
                        self.current_state().matrix,
                        pixel_bounds,
                    );
                    unsafe {
                        self.drawPath(
                            fill_path.get().cast::<RenderPath>(),
                            fill_paint.get().cast::<RenderPaint>(),
                        )
                    };
                }
            } else {
                if q.getStrokePosition() == StrokePosition::Inside {
                    unsafe { self.clipPathImplSource(p, None, 0.0, false, None) };
                } else {
                    let stroke_bounds = p.calculatePixelBounds(
                        self.current_state().matrix,
                        Some(&stroke),
                        q.getFeather(),
                        false,
                    );
                    let clip = invert_clockwise_path(
                        p,
                        p.getFillRule(),
                        self.current_state().matrix,
                        stroke_bounds,
                    );
                    unsafe { self.clipPathImplSource(&*clip.get(), None, 0.0, false, None) };
                }
                let thickened_paint = q.clone();
                unsafe {
                    (&mut *thickened_paint.get()).stroke(&stroke);
                    (&mut *thickened_paint.get()).forceClosed(true);
                    self.drawPath(path, thickened_paint.get().cast::<RenderPaint>());
                }
            }
            self.restore();
            return;
        }
        if !q.getImageTexture().is_null()
            && !unsafe { (&*self.m_context).frameSupportsImagePaintForPathsExecutable() }
        {
            self.save();
            let mut bounds = Aabb::new(0.0, 0.0, 0.0, 0.0);
            if !Self::IsAABB(p.getRawPath(), &mut bounds)
                || q.getIsStroked()
                || q.getFeather() != 0.0
            {
                bounds = p.getBounds();
                let stroke = q.getIsStroked().then(|| {
                    assert_eq!(q.getStrokePosition(), StrokePosition::Center);
                    StrokeParams {
                        thickness: q.getThickness(),
                        join: q.getJoin(),
                        cap: q.getCap(),
                        position: StrokePosition::Center,
                    }
                });
                let outset = RiveRenderPath::calculateBoundsOutset(stroke.as_ref(), q.getFeather());
                bounds = Aabb::new(
                    bounds.min_x - outset,
                    bounds.min_y - outset,
                    bounds.max_x + outset,
                    bounds.max_y + outset,
                );
                unsafe { self.clipPathImplSource(p, stroke, q.getFeather(), false, None) };
            }
            let gradient_matrix = self.current_state().matrix;
            let adjust = Mat2D([
                bounds.max_x - bounds.min_x,
                0.0,
                0.0,
                bounds.max_y - bounds.min_y,
                bounds.min_x,
                bounds.min_y,
            ]);
            self.transform(&adjust);
            let matrix = self.current_state().matrix;
            let image_matrix = mul(
                invert(*q.getImageTransform()).unwrap_or(Mat2D::IDENTITY),
                adjust,
            );
            let color = if q.getGradient().is_null() {
                q.getColor()
            } else {
                0xffffffff
            };
            let pixel_bounds = matrix.map_bounds(Aabb::new(0.0, 0.0, 1.0, 1.0)).round_out();
            let clipped_bounds = pixel_bounds.intersect(self.current_state().overallClipPixelBounds);
            if !clipped_bounds.empty()
                && !unsafe { (&*self.m_context).isOutsideCurrentFrameExecutable(&clipped_bounds) }
            {
                unsafe { self.sync_frame_allocator_epoch() };
                let mark = unsafe { (&mut *self.m_context).perFrameAllocator().mark() };
                let ptr = unsafe {
                    arena_own_image_rect(
                        self.m_context,
                        make_image_rect_draw_value(
                            pixel_bounds,
                            matrix,
                            q.getBlendMode(),
                            q.getAdditiveness(),
                            super::draw_cpp::color_modulate(
                                color,
                                self.current_state().modulatedColor,
                                self.current_state().modulatedOpacity,
                            ),
                            ref_rcp(q.getImageTexture()),
                            ref_rcp(q.getGradient().cast_mut()),
                            q.getImageSampler(),
                            gpu::DrawContents::none,
                            0,
                            None,
                            image_matrix,
                            gradient_matrix,
                            q.getInverseGradientTransform(),
                        ),
                    )
                };
                unsafe { self.clip_and_push_arena_draw(mark, ptr) };
            }
            self.restore();
            return;
        }
        let image_matrix = (!q.getImageTexture().is_null())
            .then(|| mul(self.current_state().matrix, *q.getImageTransform()));
        // Nuxie addition (UNIV-5018): upstream returns here for a feathered
        // fill whose rule is not clockwise unless the frame overrides fills to
        // clockwise, so raster-ordering and MSAA frames drew nothing where
        // clockwise-atomic frames drew the fill. Such a fill instead draws as a
        // clockwise-override frame draws it. Clockwise feathered fills, the
        // only kind the Rive editor writes, keep the upstream path.
        let clockwise_override_feather = q.getFeather() != 0.0
            && !q.getIsStroked()
            && p.getFillRule() != FillRule::Clockwise
            && !frame.clockwiseFillOverride;
        let clip_bounds = Some(self.current_state().overallClipPixelBounds);
        if q.getFeather() != 0.0 && !q.getIsStroked() {
            let matrix_max_scale = max_scale(self.current_state().matrix);
            if q.getFeather() * matrix_max_scale > 1.0 {
                let softened = p.makeSoftenedCopyForFeathering(q.getFeather(), matrix_max_scale);
                unsafe { self.sync_frame_allocator_epoch() };
                let mark = unsafe { (&mut *self.m_context).perFrameAllocator().mark() };
                let ptr = unsafe {
                    make_path_draw_from_source_with_clockwise_override_in_arena(
                        &mut *self.m_context,
                        self.current_state().matrix,
                        image_matrix,
                        softened,
                        p.getFillRule(),
                        q,
                        self.current_state().modulatedOpacity,
                        self.current_state().modulatedColor,
                        None,
                        clip_bounds,
                        clockwise_override_feather,
                    )
                };
                if let Some(ptr) = ptr {
                    unsafe { self.clip_and_push_arena_draw(mark, ptr) };
                }
                return;
            }
        }
        let path_owner = unsafe { ref_rcp(path.cast::<RiveRenderPath>()) };
        unsafe { self.sync_frame_allocator_epoch() };
        let mark = unsafe { (&mut *self.m_context).perFrameAllocator().mark() };
        let ptr = unsafe {
            make_path_draw_from_source_with_clockwise_override_in_arena(
                &mut *self.m_context,
                self.current_state().matrix,
                image_matrix,
                path_owner,
                p.getFillRule(),
                q,
                self.current_state().modulatedOpacity,
                self.current_state().modulatedColor,
                None,
                clip_bounds,
                clockwise_override_feather,
            )
        };
        if let Some(ptr) = ptr {
            unsafe { self.clip_and_push_arena_draw(mark, ptr) };
        }
    }
    unsafe fn clipPath(&mut self, path: *mut RenderPath) {
        if path.is_null() {
            return;
        }
        let p = unsafe { &*(path.cast::<RiveRenderPath>()) };
        if self.current_state().overallClipPixelBounds.empty() {
            return;
        }
        if p.getRawPath().points().is_empty() {
            self.current_state_mut().overallClipPixelBounds = gpu::IAABB::default();
            return;
        }
        let mut candidate = Aabb::new(0.0, 0.0, 0.0, 0.0);
        if unsafe { (&*self.m_context).frameSupportsClipRectsExecutable() }
            && RiveRenderer::IsAABB(p.getRawPath(), &mut candidate)
        {
            unsafe { self.clipRectImplSource(candidate, p) }
        } else {
            unsafe { self.clipPathImplSource(p, None, 0.0, false, None) }
        }
    }
    unsafe fn clipStroke(&mut self, path: *mut RenderPath, params: &StrokeParams) {
        // The public adapter performs the source lite-RTTI check before
        // supplying this concrete path pointer.
        if path.is_null() {
            return;
        }
        let path = unsafe { &*(path.cast::<RiveRenderPath>()) };
        if self.current_state().overallClipPixelBounds.empty() {
            return;
        }
        if path.getRawPath().points().is_empty() {
            self.current_state_mut().overallClipPixelBounds = gpu::IAABB::default();
            return;
        }
        unsafe { self.clipPathImplSource(path, Some(*params), 0.0, false, None) };
    }
    unsafe fn drawImage(
        &mut self,
        image: *const crate::mechanical_port::source::include::rive::renderer_hpp::RenderImage,
        sampler: ImageSampler,
        blend: BlendMode,
        opacity: f32,
    ) {
        unsafe {
            self.drawImageWithAdditiveness(image, sampler, blend, opacity, 0.0);
        }
    }
    unsafe fn drawImageWithAdditiveness(
        &mut self,
        image: *const crate::mechanical_port::source::include::rive::renderer_hpp::RenderImage,
        sampler: ImageSampler,
        blend: BlendMode,
        opacity: f32,
        additiveness: f32,
    ) {
        if image.is_null() {
            return;
        }
        let image = unsafe { &*(image.cast::<RiveRenderImage>()) };
        let blend = crate::mechanical_port::source::renderer::include::rive::renderer::rive_render_paint_hpp::foldAdditiveToSrcOver(blend);
        let texture = image.refTexture();
        if texture.get().is_null() {
            return;
        }
        let final_opacity = (opacity * self.current_state().modulatedOpacity).max(0.0);
        self.save();
        self.transform(&Mat2D([
            image.width() as f32,
            0.0,
            0.0,
            image.height() as f32,
            0.0,
            0.0,
        ]));
        if !unsafe { (&*self.m_context).frameSupportsImagePaintForPathsExecutable() } {
            let clip_bounds = self.current_state().overallClipPixelBounds;
            if clip_bounds.empty() {
                self.restore();
                return;
            }
            let b = self
                .current_state()
                .matrix
                .map_bounds(Aabb::new(0.0, 0.0, 1.0, 1.0))
                .round_out();
            let clipped = b.intersect(clip_bounds);
            if !clipped.empty()
                && !unsafe { (&*self.m_context).isOutsideCurrentFrameExecutable(&clipped) }
            {
                unsafe { self.sync_frame_allocator_epoch() };
                let mark = unsafe { (&mut *self.m_context).perFrameAllocator().mark() };
                let ptr = unsafe {
                    arena_own_image_rect(
                        self.m_context,
                        make_image_rect_draw_value(
                            b,
                            self.current_state().matrix,
                            blend,
                            additiveness,
                            super::draw_cpp::color_modulate(
                                0xffffffff,
                                self.current_state().modulatedColor,
                                final_opacity,
                            ),
                            texture,
                            rcp::new(),
                            sampler,
                            gpu::DrawContents::none,
                            0,
                            None,
                            Mat2D::IDENTITY,
                            Mat2D::IDENTITY,
                            Mat2D::IDENTITY,
                        ),
                    )
                };
                unsafe { self.clip_and_push_arena_draw(mark, ptr) };
            }
        } else {
            if self.m_unitRectPath.is_none() {
                *self.m_unitRectPath = Some(make_rcp(RiveRenderPath::default));
                let p = unsafe { &mut *self.m_unitRectPath.as_mut().unwrap().get() };
                p.line_to(1.0, 0.0);
                p.line_to(1.0, 1.0);
                p.line_to(0.0, 1.0);
            }
            let p = unsafe { &*self.m_unitRectPath.as_ref().unwrap().get() };
            let mut paint = RiveRenderPaint::new();
            // Nuxie fix (UNIV-5710): drawPath applies the scope itself, so this
            // paint takes the draw's own opacity and the scope lands once, as
            // it does for the ImageRectDraw above. Upstream hands drawPath
            // finalOpacity, which applies it twice on these frames alone.
            paint.image(texture, opacity.max(0.0));
            paint.blendMode(blend);
            paint.additiveness(additiveness);
            paint.imageSampler(sampler);
            unsafe {
                <Self as RendererContract>::drawPath(
                    self,
                    p.base.base.renderPath_const() as *mut _,
                    paint.base_ptr(),
                );
            }
        }
        self.restore();
    }
    unsafe fn drawImageMesh(
        &mut self,
        image: *const crate::mechanical_port::source::include::rive::renderer_hpp::RenderImage,
        sampler: ImageSampler,
        vertices: rcp<RenderBuffer>,
        uv: rcp<RenderBuffer>,
        indices: rcp<RenderBuffer>,
        vertex_count: u32,
        index_count: u32,
        blend: BlendMode,
        opacity: f32,
    ) {
        unsafe {
            self.drawImageMeshWithAdditiveness(
                image,
                sampler,
                vertices,
                uv,
                indices,
                vertex_count,
                index_count,
                blend,
                opacity,
                0.0,
            );
        }
    }
    unsafe fn drawImageMeshWithAdditiveness(
        &mut self,
        image: *const crate::mechanical_port::source::include::rive::renderer_hpp::RenderImage,
        sampler: ImageSampler,
        vertices: rcp<RenderBuffer>,
        uv: rcp<RenderBuffer>,
        indices: rcp<RenderBuffer>,
        _vertex_count: u32,
        index_count: u32,
        blend: BlendMode,
        opacity: f32,
        additiveness: f32,
    ) {
        if image.is_null()
            || vertices.get().is_null()
            || uv.get().is_null()
            || indices.get().is_null()
            || self.current_state().overallClipPixelBounds.empty()
            || unsafe {
                (&*self.m_context)
                    .isOutsideCurrentFrameExecutable(&self.current_state().overallClipPixelBounds)
            }
        {
            return;
        }
        let image = unsafe { &*(image.cast::<RiveRenderImage>()) };
        let blend = crate::mechanical_port::source::renderer::include::rive::renderer::rive_render_paint_hpp::foldAdditiveToSrcOver(blend);
        let texture = image.refTexture();
        if texture.get().is_null() {
            return;
        }
        let final_opacity = (opacity * self.current_state().modulatedOpacity).max(0.0);
        unsafe { self.sync_frame_allocator_epoch() };
        let mark = unsafe { (&mut *self.m_context).perFrameAllocator().mark() };
        let ptr = unsafe {
            arena_own_image_mesh(
                self.m_context,
                make_image_mesh_draw_value(
                    FULLSCREEN_PIXEL_BOUNDS,
                    self.current_state().matrix,
                    blend,
                    additiveness,
                    super::draw_cpp::color_modulate(
                        0xffffffff,
                        self.current_state().modulatedColor,
                        final_opacity,
                    ),
                    texture,
                    sampler,
                    gpu::DrawContents::none,
                    0,
                    None,
                    crate::mechanical_port::source::include::rive::refcnt_hpp::static_rcp_cast(
                        vertices,
                    ),
                    crate::mechanical_port::source::include::rive::refcnt_hpp::static_rcp_cast(uv),
                    crate::mechanical_port::source::include::rive::refcnt_hpp::static_rcp_cast(
                        indices,
                    ),
                    index_count,
                ),
            )
        };
        unsafe { self.clip_and_push_arena_draw(mark, ptr) };
    }
    fn modulateOpacity(&mut self, opacity: f32) {
        let current = self.current_state().modulatedOpacity;
        self.current_state_mut().modulatedOpacity = (current * opacity).max(0.0);
    }

    fn modulateColor(&mut self, color: u32, replace: bool) {
        let state = self.current_state_mut();
        state.modulatedColor = if replace {
            color
        } else {
            super::draw_cpp::color_modulate(state.modulatedColor, color, 1.0)
        };
    }

    // Inline in rive_renderer.hpp.
    fn currentTransform(&self, out: &mut Mat2D) -> bool {
        *out = self.current_state().matrix;
        true
    }

    // Inline in rive_renderer.hpp.
    fn currentModulatedOpacity(&self, out: &mut f32) -> bool {
        *out = self.current_state().modulatedOpacity;
        true
    }
}
