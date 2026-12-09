from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.error_response import ErrorResponse
from ...models.push_app_request import PushAppRequest
from ...models.push_app_response import PushAppResponse
from typing import cast



def _get_kwargs(
    id: str,
    *,
    body: PushAppRequest,

) -> dict[str, Any]:
    headers: dict[str, Any] = {}


    

    

    _kwargs: dict[str, Any] = {
        "method": "put",
        "url": "/api/v1/system/push-apps/{id}".format(id=quote(str(id), safe=""),),
    }

    _kwargs["json"] = body.to_dict()

    headers["Content-Type"] = "application/json"

    _kwargs["headers"] = headers
    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> ErrorResponse | PushAppResponse:
    if response.status_code == 200:
        response_200 = PushAppResponse.from_dict(response.json())



        return response_200

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[ErrorResponse | PushAppResponse]:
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
    body: PushAppRequest,

) -> Response[ErrorResponse | PushAppResponse]:
    """ PUT /api/v1/system/push-apps/{id} — replaces it, its secret kept unless
    the request sets one.

    Args:
        id (str):
        body (PushAppRequest): A push app, whole: a `PUT` replaces it, keeping its secret when
            `secret` is left out.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | PushAppResponse]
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
    body: PushAppRequest,

) -> ErrorResponse | PushAppResponse | None:
    """ PUT /api/v1/system/push-apps/{id} — replaces it, its secret kept unless
    the request sets one.

    Args:
        id (str):
        body (PushAppRequest): A push app, whole: a `PUT` replaces it, keeping its secret when
            `secret` is left out.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | PushAppResponse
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
    body: PushAppRequest,

) -> Response[ErrorResponse | PushAppResponse]:
    """ PUT /api/v1/system/push-apps/{id} — replaces it, its secret kept unless
    the request sets one.

    Args:
        id (str):
        body (PushAppRequest): A push app, whole: a `PUT` replaces it, keeping its secret when
            `secret` is left out.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | PushAppResponse]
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
    body: PushAppRequest,

) -> ErrorResponse | PushAppResponse | None:
    """ PUT /api/v1/system/push-apps/{id} — replaces it, its secret kept unless
    the request sets one.

    Args:
        id (str):
        body (PushAppRequest): A push app, whole: a `PUT` replaces it, keeping its secret when
            `secret` is left out.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | PushAppResponse
     """


    return (await asyncio_detailed(
        id=id,
client=client,
body=body,

    )).parsed
