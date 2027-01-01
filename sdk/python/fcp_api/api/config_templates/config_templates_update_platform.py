from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.config_template_response import ConfigTemplateResponse
from ...models.error_response import ErrorResponse
from ...models.update_config_template_request import UpdateConfigTemplateRequest
from typing import cast



def _get_kwargs(
    id: str,
    *,
    body: UpdateConfigTemplateRequest,

) -> dict[str, Any]:
    headers: dict[str, Any] = {}


    

    

    _kwargs: dict[str, Any] = {
        "method": "patch",
        "url": "/api/v1/system/config-templates/{id}".format(id=quote(str(id), safe=""),),
    }

    _kwargs["json"] = body.to_dict()

    headers["Content-Type"] = "application/json"

    _kwargs["headers"] = headers
    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> ConfigTemplateResponse | ErrorResponse:
    if response.status_code == 200:
        response_200 = ConfigTemplateResponse.from_dict(response.json())



        return response_200

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[ConfigTemplateResponse | ErrorResponse]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    id: str,
    *,
    client: AuthenticatedClient | Client,
    body: UpdateConfigTemplateRequest,

) -> Response[ConfigTemplateResponse | ErrorResponse]:
    """ PATCH /api/v1/system/config-templates/:id — change a platform template
    for every tenant without a copy. A starter changed here is no longer
    brought up to later releases' starter until it is reset.

    Args:
        id (str):
        body (UpdateConfigTemplateRequest): Update config template request.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ConfigTemplateResponse | ErrorResponse]
     """


    kwargs = _get_kwargs(
        id=id,
body=body,

    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)

def sync(
    id: str,
    *,
    client: AuthenticatedClient | Client,
    body: UpdateConfigTemplateRequest,

) -> ConfigTemplateResponse | ErrorResponse | None:
    """ PATCH /api/v1/system/config-templates/:id — change a platform template
    for every tenant without a copy. A starter changed here is no longer
    brought up to later releases' starter until it is reset.

    Args:
        id (str):
        body (UpdateConfigTemplateRequest): Update config template request.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ConfigTemplateResponse | ErrorResponse
     """


    return sync_detailed(
        id=id,
client=client,
body=body,

    ).parsed

async def asyncio_detailed(
    id: str,
    *,
    client: AuthenticatedClient | Client,
    body: UpdateConfigTemplateRequest,

) -> Response[ConfigTemplateResponse | ErrorResponse]:
    """ PATCH /api/v1/system/config-templates/:id — change a platform template
    for every tenant without a copy. A starter changed here is no longer
    brought up to later releases' starter until it is reset.

    Args:
        id (str):
        body (UpdateConfigTemplateRequest): Update config template request.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ConfigTemplateResponse | ErrorResponse]
     """


    kwargs = _get_kwargs(
        id=id,
body=body,

    )

    response = await client.get_async_httpx_client().request(
        **kwargs
    )

    return _build_response(client=client, response=response)

async def asyncio(
    id: str,
    *,
    client: AuthenticatedClient | Client,
    body: UpdateConfigTemplateRequest,

) -> ConfigTemplateResponse | ErrorResponse | None:
    """ PATCH /api/v1/system/config-templates/:id — change a platform template
    for every tenant without a copy. A starter changed here is no longer
    brought up to later releases' starter until it is reset.

    Args:
        id (str):
        body (UpdateConfigTemplateRequest): Update config template request.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ConfigTemplateResponse | ErrorResponse
     """


    return (await asyncio_detailed(
        id=id,
client=client,
body=body,

    )).parsed
